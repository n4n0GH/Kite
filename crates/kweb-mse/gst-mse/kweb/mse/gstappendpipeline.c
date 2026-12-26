/* GStreamer
 *
 * SPDX-License-Identifier: LGPL-2.1
 *
 * Copyright (C) 2016, 2017 Metrological Group B.V.
 * Copyright (C) 2016, 2017 Igalia S.L
 * Copyright (C) 2022, 2023 Collabora Ltd.
 *
 * This library is free software; you can redistribute it and/or
 * modify it under the terms of the GNU Library General Public
 * License as published by the Free Software Foundation; either
 * version 2 of the License, or (at your option) any later version.
 *
 * This library is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
 * Library General Public License for more details.
 *
 * You should have received a copy of the GNU Library General Public
 * License along with this library; if not, write to the
 * Free Software Foundation, Inc., 51 Franklin St, Fifth Floor,
 * Boston, MA 02110-1301, USA.
 */

#ifdef HAVE_CONFIG_H
#include "config.h"
#endif

#include "gstappendpipeline-private.h"

#include "mse.h"

#include "gstmselogging-private.h"
#include "gstmsemediatype-private.h"
#include "gstmediasourcetrack-private.h"

#include <gst/gst.h>
#include <gst/app/gstappsrc.h>
#include <gst/app/gstappsink.h>

/* (kweb) gst_state_change_return_get_name came with GStreamer 1.28; the Flatpak's
 * runtime has 1.26. */
#if !GST_CHECK_VERSION(1, 28, 0)
static const gchar *
gst_state_change_return_get_name (GstStateChangeReturn ret)
{
  switch (ret) {
    case GST_STATE_CHANGE_FAILURE:
      return "FAILURE";
    case GST_STATE_CHANGE_SUCCESS:
      return "SUCCESS";
    case GST_STATE_CHANGE_ASYNC:
      return "ASYNC";
    case GST_STATE_CHANGE_NO_PREROLL:
      return "NO_PREROLL";
  }
  return "UNKNOWN";
}
#endif

typedef enum
{
  PARSE_ERROR,
  IGNORED,
  ADDED,
} AddTrackResult;

typedef struct
{
  KwebAppendPipeline *pipeline;
  GstTask *task;
  GRecMutex mutex;
  GstBus *bus;
} BackgroundTask;

typedef struct
{
  KwebAppendPipelineCallbacks callbacks;
  gpointer user_data;
} Callbacks;

typedef struct
{
  KwebAppendPipeline *parent;
  GstPad *src_pad;
  GstAppSink *sink;
  KwebMediaSourceTrack *mse_track;
  GstStream *stream;
  GstClockTime previous_pts;
} Track;

typedef struct
{
  GstClockTime duration;
  GPtrArray *video_tracks;
  GPtrArray *audio_tracks;
  GPtrArray *text_tracks;
} InitSegment;

struct _KwebAppendPipeline
{
  GstObject parent_instance;

  GstPipeline *pipeline;
  GstAppSrc *src;
  GstElement *parsebin;
  GstBus *bus;

  GstStreamCollection *streams;
  GArray *tracks;

  gboolean received_init_segment;
  gboolean have_outstanding_samples;
  InitSegment init_segment;
  /* kweb: what an MP4's header says of its length (see read_mp4_header). */
  gboolean mp4_header_read;
  GstClockTime mp4_duration;

  /* (kweb: set by the pipeline's threads and read by the source buffer's: atomic) */
  gboolean encountered_error;

  BackgroundTask *task;

  Callbacks callbacks;
};

G_DEFINE_TYPE (KwebAppendPipeline, kweb_append_pipeline, GST_TYPE_OBJECT);

#define END_OF_APPEND "end-of-append"
#define ABORT "abort"
#define SHUTDOWN "shutdown"

static void process_init_segment (KwebAppendPipeline *);

static gboolean
send_abort (KwebAppendPipeline * self)
{
  return gst_bus_post (self->bus, gst_message_new_application (NULL,
          gst_structure_new_empty (ABORT)));
}

static gboolean
send_shutdown (KwebAppendPipeline * self)
{
  return gst_bus_post (self->bus, gst_message_new_application (NULL,
          gst_structure_new_empty (SHUTDOWN)));
}

static GstEvent *
new_end_of_append_event (void)
{
  GstStructure *structure = gst_structure_new_empty (END_OF_APPEND);
  return gst_event_new_custom (GST_EVENT_CUSTOM_DOWNSTREAM, structure);
}

static gboolean
is_end_of_append_event (GstEvent * event)
{
  return GST_EVENT_TYPE (event) == GST_EVENT_CUSTOM_DOWNSTREAM
      && gst_event_has_name (event, END_OF_APPEND);
}

static inline guint
n_tracks (KwebAppendPipeline * self)
{
  return self->tracks->len;
}

static inline Track *
index_track (KwebAppendPipeline * self, guint i)
{
  return &g_array_index (self->tracks, Track, i);
}

static inline void
call_parse_error (KwebAppendPipeline * self)
{
  KwebAppendPipelineCallbacks *callbacks = &self->callbacks.callbacks;
  gpointer user_data = self->callbacks.user_data;

  /* kweb: here, for every kind of failure: whoever is told looks at it. */
  g_atomic_int_set (&self->encountered_error, TRUE);
  if (callbacks->error) {
    callbacks->error (self, user_data);
    GST_TRACE_OBJECT (self, "done");
  } else {
    GST_TRACE_OBJECT (self, "dropping");
  }
}

static inline void
call_received_init_segment (KwebAppendPipeline * self)
{
  KwebAppendPipelineCallbacks *callbacks = &self->callbacks.callbacks;
  gpointer user_data = self->callbacks.user_data;

  if (callbacks->received_init_segment) {
    callbacks->received_init_segment (self, user_data);
    GST_TRACE_OBJECT (self, "done");
  } else {
    GST_TRACE_OBJECT (self, "dropping");
  }
}

static inline void
call_new_sample (KwebAppendPipeline * self, KwebMediaSourceTrack * track,
    GstSample * sample)
{
  KwebAppendPipelineCallbacks *callbacks = &self->callbacks.callbacks;
  gpointer user_data = self->callbacks.user_data;

  if (callbacks->new_sample) {
    callbacks->new_sample (self, track, sample, user_data);
    GST_TRACE_OBJECT (self, "done");
  } else {
    GST_TRACE_OBJECT (self, "dropping");
  }
}

static inline void
call_duration_changed (KwebAppendPipeline * self)
{
  KwebAppendPipelineCallbacks *callbacks = &self->callbacks.callbacks;
  gpointer user_data = self->callbacks.user_data;

  if (callbacks->duration_changed) {
    callbacks->duration_changed (self, user_data);
    GST_TRACE_OBJECT (self, "done");
  } else {
    GST_TRACE_OBJECT (self, "dropping");
  }
}

/* kweb */
static inline void
call_end_of_append (KwebAppendPipeline * self)
{
  KwebAppendPipelineCallbacks *callbacks = &self->callbacks.callbacks;
  gpointer user_data = self->callbacks.user_data;

  if (callbacks->end_of_append) {
    callbacks->end_of_append (self, user_data);
  }
}

static inline void
call_eos (KwebAppendPipeline * self, KwebMediaSourceTrack * track)
{
  KwebAppendPipelineCallbacks *callbacks = &self->callbacks.callbacks;
  gpointer user_data = self->callbacks.user_data;

  if (callbacks->eos) {
    callbacks->eos (self, track, user_data);
    GST_TRACE_OBJECT (self, "done");
  } else {
    GST_TRACE_OBJECT (self, "dropping");
  }
}

static inline GstSample *
patch_missing_duration (KwebAppendPipeline * self, GstSample * sample)
{
  GstBuffer *buffer = gst_sample_get_buffer (sample);
  if (!GST_BUFFER_DURATION_IS_VALID (buffer)) {
    GST_BUFFER_DURATION (buffer) = GST_SECOND / 60;
    GST_TRACE_OBJECT (self, "sample is missing duration, patched to %"
        GST_TIMEP_FORMAT, &buffer->duration);
  }
  return sample;
}

static inline GstSample *
patch_missing_pts (KwebAppendPipeline * self, GstSample * sample, GstClockTime
    fallback)
{
  GstBuffer *buffer = gst_sample_get_buffer (sample);
  if (!GST_BUFFER_PTS_IS_VALID (buffer) && GST_CLOCK_TIME_IS_VALID (fallback)) {
    GST_TRACE_OBJECT (self, "sample is missing pts, patching with %"
        GST_TIMEP_FORMAT, &fallback);
    GST_BUFFER_PTS (buffer) = fallback;
  }
  return sample;
}

static inline GstSample *
patch_missing_dts (KwebAppendPipeline * self, GstSample * sample)
{
  GstBuffer *buffer = gst_sample_get_buffer (sample);
  if (!GST_BUFFER_DTS_IS_VALID (buffer) && GST_BUFFER_PTS_IS_VALID (buffer)) {
    GST_TRACE_OBJECT (self, "sample is missing dts, patching with pts %"
        GST_TIMEP_FORMAT, &buffer->pts);
    GST_BUFFER_DTS (buffer) = GST_BUFFER_PTS (buffer);
  }
  return sample;
}

static gboolean
consume_sample_from_track (KwebAppendPipeline * self, Track * track)
{
  GstSample *sample = gst_app_sink_try_pull_sample (track->sink, 0);
  if (sample == NULL) {
    return FALSE;
  }
  GstBuffer *buffer = gst_sample_get_buffer (sample);
  if (!GST_IS_BUFFER (buffer)) {
    GST_WARNING_OBJECT (self, "got null buffer in sample");
    goto done;
  }
  sample = patch_missing_pts (self, sample, track->previous_pts);
  sample = patch_missing_duration (self, sample);
  sample = patch_missing_dts (self, sample);
  track->previous_pts = GST_BUFFER_PTS (buffer);
  call_new_sample (self, track->mse_track, sample);

done:
  gst_clear_sample (&sample);
  return TRUE;
}

static void
consume_all_samples (KwebAppendPipeline * self)
{
  if (!self->received_init_segment) {
    GST_DEBUG_OBJECT (self, "not all tracks are available, delaying");
    self->have_outstanding_samples = TRUE;
    return;
  }
  guint track_count = n_tracks (self);
  while (TRUE) {
    gboolean sample_consumed = FALSE;
    for (guint i = 0; i < track_count; i++) {
      Track *track = index_track (self, i);
      sample_consumed |= consume_sample_from_track (self, track);
    }
    if (!sample_consumed) {
      break;
    }
  }
  call_duration_changed (self);
  self->have_outstanding_samples = FALSE;
}

static void
handle_shutdown (BackgroundTask * task)
{
  gst_task_stop (task->task);
  KwebAppendPipeline *self = task->pipeline;
  guint track_count = n_tracks (self);
  for (guint i = 0; i < track_count; i++) {
    Track *track = index_track (self, i);
    call_eos (self, track->mse_track);
  }
  call_eos (self, NULL);
}

static void
handle_abort (BackgroundTask * task)
{
  gst_task_stop (task->task);
}

static void
task_function (gpointer user_data)
{
  BackgroundTask *task = (BackgroundTask *) user_data;
  KwebAppendPipeline *self = task->pipeline;
  GstMessage *message = gst_bus_timed_pop (task->bus, GST_CLOCK_TIME_NONE);
  switch (GST_MESSAGE_TYPE (message)) {
    case GST_MESSAGE_APPLICATION:{
      if (gst_message_has_name (message, END_OF_APPEND)) {
        GST_TRACE_OBJECT (self, "end of append");
        consume_all_samples (self);
        /* kweb: only now is the append done. */
        call_end_of_append (self);
        goto done;
      }
      if (gst_message_has_name (message, SHUTDOWN)) {
        GST_DEBUG_OBJECT (self, "shutdown");
        handle_shutdown (task);
        goto done;
      }
      if (gst_message_has_name (message, ABORT)) {
        GST_DEBUG_OBJECT (self, "abort");
        handle_abort (task);
        goto done;
      }
      g_error ("received unsupported application message");
    }
    case GST_MESSAGE_STREAM_COLLECTION:{
      GST_DEBUG_OBJECT (self, "stream collection");
      GstStreamCollection *streams;
      gst_message_parse_stream_collection (message, &streams);
      gst_clear_object (&self->streams);
      self->streams = streams;
      process_init_segment (self);
      goto done;
    }
    case GST_MESSAGE_EOS:
      GST_DEBUG_OBJECT (self, "end of stream");
      if (self->have_outstanding_samples) {
        GST_DEBUG_OBJECT (self, "consuming remaining samples before EOS");
        consume_all_samples (self);
      }
      handle_shutdown (task);
      goto done;
    case GST_MESSAGE_ERROR:
      GST_DEBUG_OBJECT (self, "error: %" GST_PTR_FORMAT, message);
      /* kweb: stopped before it is said, as whoever is told starts it again. (The
       * tracks have not ended: what they have so far is not all there will be.) */
      gst_task_stop (task->task);
      call_parse_error (self);
      goto done;
    default:
      GST_TRACE_OBJECT (self, "ignoring message %" GST_PTR_FORMAT, message);
      goto done;
  }
done:
  gst_message_unref (message);
}

static inline GstAppSink *
new_appsink (KwebAppendPipeline * self, GstStreamType type)
{
  const gchar *type_name = gst_stream_type_get_name (type);
  gchar *name = g_strdup_printf ("%s-%u", type_name, n_tracks (self));
  GstAppSink *appsink =
      GST_APP_SINK (gst_element_factory_make ("appsink", name));
  gst_base_sink_set_sync (GST_BASE_SINK (appsink), FALSE);
  gst_base_sink_set_async_enabled (GST_BASE_SINK (appsink), FALSE);
  gst_base_sink_set_drop_out_of_segment (GST_BASE_SINK (appsink), FALSE);
  gst_base_sink_set_last_sample_enabled (GST_BASE_SINK (appsink), FALSE);
  g_free (name);
  return appsink;
}

static GstPadProbeReturn
black_hole_probe (GstPad * pad, GstPadProbeInfo * info, gpointer user_data)
{
  g_return_val_if_fail (GST_PAD_PROBE_INFO_TYPE (info) &
      GST_PAD_PROBE_TYPE_BUFFER, GST_PAD_PROBE_DROP);
  return GST_PAD_PROBE_DROP;
}

static GstPadProbeReturn
event_probe (GstPad * pad, GstPadProbeInfo * info, gpointer user_data)
{
  KwebAppendPipeline *self = KWEB_APPEND_PIPELINE (user_data);
  GstEvent *event = GST_PAD_PROBE_INFO_EVENT (info);

  if (is_end_of_append_event (event)) {
    GST_TRACE_OBJECT (self, "end of append event");
    if (gst_bus_post (self->bus, gst_message_new_application (NULL,
                gst_structure_new_empty (END_OF_APPEND)))) {
      return GST_PAD_PROBE_DROP;
    } else {
      GST_ERROR_OBJECT (self, "failed to post end of append");
      goto error;
    }
  }

  if (GST_EVENT_TYPE (event) == GST_EVENT_EOS) {
    GST_DEBUG_OBJECT (self, "eos event");
    if (send_shutdown (self)) {
      return GST_PAD_PROBE_OK;
    } else {
      GST_ERROR_OBJECT (self, "failed to post shutdown");
      goto error;
    }
  }

  return GST_PAD_PROBE_OK;

error:
  GST_PAD_PROBE_INFO_FLOW_RETURN (info) = GST_FLOW_ERROR;
  gst_event_unref (event);
  return GST_PAD_PROBE_HANDLED;
}

static GstPadProbeReturn av1_caps_query_probe (GstPad * pad,
    GstPadProbeInfo * info, gpointer user_data);

static inline GPtrArray *init_segment_tracks_for (InitSegment * self,
    GstStreamType type);

/* kweb: after a restart (kweb_append_pipeline_restart) the header goes through again and
 * its streams come anew: each is the track it was, which has a buffer, a feed and a pad
 * of the player's. */
static KwebMediaSourceTrack *
track_from_before (KwebAppendPipeline * self, GstStreamType type,
    const gchar * id)
{
  GPtrArray *tracks = init_segment_tracks_for (&self->init_segment, type);
  for (guint i = 0; i < tracks->len; i++) {
    KwebMediaSourceTrack *track = g_ptr_array_index (tracks, i);
    if (g_strcmp0 (kweb_media_source_track_get_id (track), id) == 0) {
      return gst_object_ref (track);
    }
  }
  return NULL;
}

static AddTrackResult
add_track (KwebAppendPipeline * self, GstPad * pad, GstStream * stream,
    GstCaps * caps, Track * added_track)
{
  GstStreamType type = gst_stream_get_stream_type (stream);
  KwebMediaSourceTrackType track_type =
      kweb_media_source_track_type_from_stream_type (type);

  switch (type) {
    case GST_STREAM_TYPE_AUDIO:
    case GST_STREAM_TYPE_TEXT:
    case GST_STREAM_TYPE_VIDEO:
      break;
    default:{
      GST_DEBUG_OBJECT (self, "unexpected caps %" GST_PTR_FORMAT
          ", using black hole probe", caps);
      gst_pad_add_probe (pad, GST_PAD_PROBE_TYPE_BUFFER, black_hole_probe, self,
          NULL);
      return IGNORED;
    }
  }

  if (type != GST_STREAM_TYPE_TEXT &&
      !kweb_media_source_media_type_is_caps_supported (caps)) {
    GST_ERROR_OBJECT (self, "unsupported caps: %" GST_PTR_FORMAT, caps);
    return PARSE_ERROR;
  }

  GstAppSink *appsink = new_appsink (self, type);
  gst_bin_add (GST_BIN (self->pipeline), GST_ELEMENT (appsink));
  gst_element_sync_state_with_parent (GST_ELEMENT (appsink));

  if (type == GST_STREAM_TYPE_VIDEO) {
    gst_pad_add_probe (pad,
        GST_PAD_PROBE_TYPE_QUERY_DOWNSTREAM | GST_PAD_PROBE_TYPE_PUSH,
        av1_caps_query_probe, NULL, NULL);
  }
  GstPad *appsink_pad =
      gst_element_get_static_pad (GST_ELEMENT (appsink), "sink");
  GstPadLinkReturn link_result = gst_pad_link (pad, appsink_pad);
  gst_clear_object (&appsink_pad);
  if (GST_PAD_LINK_FAILED (link_result)) {
    g_error ("failed to link parser to appsink: %s",
        gst_pad_link_get_name (link_result));
  }

  KwebMediaSourceTrack *mse_track =
      track_from_before (self, type, GST_OBJECT_NAME (appsink));
  if (mse_track == NULL) {
    mse_track = kweb_media_source_track_new_with_initial_caps (track_type,
        GST_OBJECT_NAME (appsink), caps);
  }

  Track track_template = {
    .parent = self,
    .sink = gst_object_ref (appsink),
    .src_pad = gst_object_ref (pad),
    .stream = gst_object_ref (stream),
    .mse_track = mse_track,
    .previous_pts = GST_CLOCK_TIME_NONE,
  };
  g_array_append_val (self->tracks, track_template);

  GST_TRACE_OBJECT (self, "added appsink %s to pad %s",
      GST_OBJECT_NAME (appsink), GST_OBJECT_NAME (pad));

  *added_track = track_template;

  return ADDED;
}

static void
clear_track (Track * track)
{
  gst_clear_object (&track->sink);
  gst_clear_object (&track->src_pad);
  gst_clear_object (&track->mse_track);
  gst_clear_object (&track->stream);
}

static inline GPtrArray *
init_segment_tracks_for (InitSegment * self, GstStreamType type)
{
  switch (type) {
    case GST_STREAM_TYPE_AUDIO:
      return self->audio_tracks;
    case GST_STREAM_TYPE_TEXT:
      return self->text_tracks;
    case GST_STREAM_TYPE_VIDEO:
      return self->video_tracks;
    default:
      g_assert_not_reached ();
      return NULL;
  }
}

static void
process_init_segment_track (GstPad * pad, KwebAppendPipeline * self)
{
  GST_OBJECT_LOCK (self);
  InitSegment *init_segment = &self->init_segment;
  GstStream *stream = gst_pad_get_stream (pad);
  GstCaps *caps = gst_stream_get_caps (stream);
  GST_DEBUG_OBJECT (self, "%" GST_PTR_FORMAT " got caps %" GST_PTR_FORMAT, pad,
      caps);

  if (gst_pad_is_linked (pad)) {
    GST_TRACE_OBJECT (self, "%" GST_PTR_FORMAT " is already linked, skipping",
        pad);
    goto done;
  }

  if (!GST_IS_CAPS (caps)) {
    GST_ERROR_OBJECT (self, "no caps on %" GST_PTR_FORMAT
        " after stream collection", pad);
    call_parse_error (self);
    goto done;
  }

  Track track;
  AddTrackResult result = add_track (self, pad, stream, caps, &track);
  KwebMediaSourceTrack *mse_track = track.mse_track;
  switch (result) {
    case ADDED:{
      GstStreamType type = gst_stream_get_stream_type (stream);
      GPtrArray *tracks = init_segment_tracks_for (init_segment, type);
      if (g_ptr_array_find (tracks, mse_track, NULL)) {
        break;
      }
      if (tracks->len < 1) {
        kweb_media_source_track_set_active (mse_track, TRUE);
      }
      g_ptr_array_add (tracks, gst_object_ref (mse_track));
      break;
    }
    case IGNORED:
      break;
    case PARSE_ERROR:
      call_parse_error (self);
      break;
  }

done:
  gst_clear_object (&stream);
  gst_clear_caps (&caps);
  GST_OBJECT_UNLOCK (self);
}

static void
on_pad_added (GstElement * parsebin, GstPad * pad, gpointer user_data)
{
  KwebAppendPipeline *self = KWEB_APPEND_PIPELINE (user_data);
  process_init_segment_track (pad, self);
  process_init_segment (self);
}

static gboolean
has_track_for_stream (KwebAppendPipeline * self, GstStream * stream)
{
  guint track_count = n_tracks (self);
  for (guint i = 0; i < track_count; i++) {
    Track *track = index_track (self, i);
    if (track->stream == stream) {
      return TRUE;
    }
  }
  return FALSE;
}

static gboolean
has_all_tracks (KwebAppendPipeline * self)
{
  if (!GST_IS_STREAM_COLLECTION (self->streams)) {
    return FALSE;
  }
  for (guint i = 0; i < gst_stream_collection_get_size (self->streams); i++) {
    GstStream *stream = gst_stream_collection_get_stream (self->streams, i);
    switch (gst_stream_get_stream_type (stream)) {
      case GST_STREAM_TYPE_AUDIO:
      case GST_STREAM_TYPE_VIDEO:
      case GST_STREAM_TYPE_TEXT:
        break;
      default:
        continue;
    }
    if (!has_track_for_stream (self, stream)) {
      return FALSE;
    }
  }
  return TRUE;
}

static void
process_init_segment (KwebAppendPipeline * self)
{
  gint64 duration;
  InitSegment *init_segment = &self->init_segment;

  GST_OBJECT_LOCK (self);

  if (!has_all_tracks (self)) {
    goto done;
  }

  if (self->mp4_header_read) {
    duration = self->mp4_duration;
    init_segment->duration = self->mp4_duration;
  } else if (gst_element_query_duration (self->parsebin, GST_FORMAT_TIME,
          &duration)) {
    init_segment->duration = MAX (0, duration);
  } else {
    init_segment->duration = GST_CLOCK_TIME_NONE;
  }

  GST_DEBUG_OBJECT (self, "init segment says duration=%" GST_TIME_FORMAT,
      GST_TIME_ARGS ((GstClockTime) duration));

  self->received_init_segment = TRUE;

  call_received_init_segment (self);

done:
  GST_OBJECT_UNLOCK (self);
}

static inline void
init_segment_init (InitSegment * self)
{
  self->audio_tracks = g_ptr_array_new_with_free_func (gst_object_unref);
  self->text_tracks = g_ptr_array_new_with_free_func (gst_object_unref);
  self->video_tracks = g_ptr_array_new_with_free_func (gst_object_unref);
  self->duration = GST_CLOCK_TIME_NONE;
}

static inline void
init_segment_finalize (InitSegment * self)
{
  g_ptr_array_free (self->audio_tracks, TRUE);
  g_ptr_array_free (self->text_tracks, TRUE);
  g_ptr_array_free (self->video_tracks, TRUE);
}

static GArray *
new_tracks_array (void)
{
  GArray *tracks = g_array_new (TRUE, TRUE, sizeof (Track));
  g_array_set_clear_func (tracks, (GDestroyNotify) clear_track);
  return tracks;
}

static BackgroundTask *
background_task_new (KwebAppendPipeline * pipeline)
{
  BackgroundTask *task = g_new0 (BackgroundTask, 1);
  g_rec_mutex_init (&task->mutex);
  task->task = gst_task_new (task_function, task, NULL);
  task->pipeline = pipeline;
  task->bus = gst_object_ref (pipeline->bus);
  gst_task_set_lock (task->task, &task->mutex);
  return task;
}

static gboolean
background_task_start (BackgroundTask * task)
{
  gst_bus_set_flushing (task->bus, FALSE);
  gchar *name = g_strdup_printf ("%s:bg", GST_OBJECT_NAME (task->pipeline));
  g_object_set (task->task, "name", name, NULL);
  g_clear_pointer (&name, g_free);
  return gst_task_start (task->task);
}

static gboolean
background_task_stop (BackgroundTask * task)
{
  send_abort (task->pipeline);
  gst_task_join (task->task);
  gst_bus_set_flushing (task->bus, TRUE);
  return TRUE;
}

static void
background_task_cleanup (gpointer ptr)
{
  BackgroundTask *task = (BackgroundTask *) ptr;
  background_task_stop (task);
  task->pipeline = NULL;
  gst_clear_object (&task->task);
  gst_clear_object (&task->bus);
  g_rec_mutex_clear (&task->mutex);
  g_free (task);
}

/* kweb: AV1 from a source buffer is kept in temporal units. parsebin answers a
 * parser's caps question with what the decoders in the registry take, and av1parse
 * (GStreamer 1.26) asks with a filter made of them, a hardware decoder's
 * alignment=frame first (vaav1dec): av1parse then cut each temporal unit into frames,
 * all but the first without a timestamp, and the source buffer got samples it could
 * not place: the video played in jerks or stopped after its first picture. A source
 * buffer's samples are the container's, a temporal unit each; the playback
 * pipeline's own parser cuts them for its decoder. Returns the answer for an AV1
 * caps question, or NULL for any other. */
static GstCaps *
av1_temporal_unit_caps (GstQuery * query)
{
  GstCaps *filter = NULL;
  gst_query_parse_caps (query, &filter);
  GstCaps *caps = gst_caps_from_string
      ("video/x-av1, stream-format=(string)obu-stream, alignment=(string)tu");
  if (filter != NULL) {
    GstCaps *both =
        gst_caps_intersect_full (filter, caps, GST_CAPS_INTERSECT_FIRST);
    gst_caps_unref (caps);
    caps = both;
  }
  if (gst_caps_is_empty (caps)) {
    gst_caps_unref (caps);
    return NULL;
  }
  return caps;
}

/* Asked while parsebin has not exposed the parser's pad yet. */
static gboolean
on_autoplug_query (GstElement * parsebin, GstPad * pad, GstElement * child,
    GstQuery * query, gpointer user_data)
{
  if (GST_QUERY_TYPE (query) != GST_QUERY_CAPS || child == NULL) {
    return FALSE;
  }
  GstElementFactory *factory = gst_element_get_factory (child);
  /* (kweb: kweb's own copy of the parser too, kwebav1parse, which parsebin takes
   * before GStreamer's.) */
  if (factory == NULL
      || (g_strcmp0 (GST_OBJECT_NAME (factory), "av1parse") != 0
          && g_strcmp0 (GST_OBJECT_NAME (factory), "kwebav1parse") != 0)) {
    return FALSE;
  }
  GstCaps *caps = av1_temporal_unit_caps (query);
  if (caps == NULL) {
    return FALSE;
  }
  gst_query_set_caps_result (query, caps);
  gst_caps_unref (caps);
  return TRUE;
}

/* Asked once the pad is exposed and linked to its appsink, which takes anything:
 * av1parse negotiates again then (the link's reconfigure) and, with no answer here,
 * takes its filter's first choice. Only questions about AV1 are answered. */
static GstPadProbeReturn
av1_caps_query_probe (GstPad * pad, GstPadProbeInfo * info, gpointer user_data)
{
  GstQuery *query = GST_PAD_PROBE_INFO_QUERY (info);
  if (GST_QUERY_TYPE (query) != GST_QUERY_CAPS) {
    return GST_PAD_PROBE_OK;
  }
  GstCaps *filter = NULL;
  gst_query_parse_caps (query, &filter);
  if (filter == NULL || gst_caps_is_empty (filter) || gst_caps_is_any (filter)
      || !gst_structure_has_name (gst_caps_get_structure (filter, 0),
          "video/x-av1")) {
    return GST_PAD_PROBE_OK;
  }
  GstCaps *caps = av1_temporal_unit_caps (query);
  if (caps == NULL) {
    return GST_PAD_PROBE_OK;
  }
  gst_query_set_caps_result (query, caps);
  gst_caps_unref (caps);
  return GST_PAD_PROBE_HANDLED;
}

/* kweb: encrypted streams (Common Encryption) are kept as they are: parsebin would put
 * a decryptor after the demuxer, which waits there for the page's key. Samples are
 * decrypted as they are played, in the player's pipeline (kweb_mse::decryptor). The
 * values of parsebin's GstAutoplugSelectResult: 0 try, 1 expose. */
static gint
on_autoplug_select (GstElement * parsebin, GstPad * pad, GstCaps * caps,
    GstElementFactory * factory, gpointer user_data)
{
  const gchar *klass =
      gst_element_factory_get_metadata (factory, GST_ELEMENT_METADATA_KLASS);
  if (klass != NULL && g_strrstr (klass, "Decryptor") != NULL) {
    return 1;
  }
  return 0;
}

static void
kweb_append_pipeline_init (KwebAppendPipeline * self)
{
  GstElement *appsrc = GST_ELEMENT (gst_element_factory_make ("appsrc", "src"));
  GstElement *parsebin =
      GST_ELEMENT (gst_element_factory_make ("parsebin", "parse"));
  GstElement *pipeline = gst_pipeline_new ("append-pipeline");

  GstPad *appsrc_pad = GST_PAD (gst_element_get_static_pad (appsrc, "src"));
  gst_pad_add_probe (appsrc_pad, GST_PAD_PROBE_TYPE_EVENT_DOWNSTREAM,
      event_probe, self, NULL);
  gst_object_unref (appsrc_pad);

  gst_bin_add_many (GST_BIN (pipeline), appsrc, parsebin, NULL);
  if (!gst_element_link (appsrc, parsebin)) {
    g_error ("failed to link appsrc to parsebin");
  }

  self->bus = gst_pipeline_get_bus (GST_PIPELINE (pipeline));
  self->pipeline = gst_object_ref_sink (GST_PIPELINE (pipeline));
  self->src = GST_APP_SRC (appsrc);
  self->parsebin = parsebin;

  self->task = background_task_new (self);

  g_signal_connect_object (parsebin, "pad-added", G_CALLBACK (on_pad_added),
      self, 0);
  g_signal_connect (parsebin, "autoplug-query", G_CALLBACK (on_autoplug_query),
      NULL);
  g_signal_connect (parsebin, "autoplug-select",
      G_CALLBACK (on_autoplug_select), NULL);

  self->received_init_segment = FALSE;
  g_atomic_int_set (&self->encountered_error, FALSE);
  self->tracks = new_tracks_array ();
  init_segment_init (&self->init_segment);
}

static void
kweb_append_pipeline_dispose (GObject * object)
{
  KwebAppendPipeline *self = (KwebAppendPipeline *) object;

  send_shutdown (self);
  g_clear_pointer (&self->task, background_task_cleanup);

  gst_element_set_state (GST_ELEMENT (self->pipeline), GST_STATE_NULL);

  G_OBJECT_CLASS (kweb_append_pipeline_parent_class)->dispose (object);
}

static void
kweb_append_pipeline_finalize (GObject * object)
{
  KwebAppendPipeline *self = (KwebAppendPipeline *) object;

  gst_clear_object (&self->pipeline);
  gst_clear_object (&self->bus);

  init_segment_finalize (&self->init_segment);

  g_array_free (self->tracks, TRUE);
  gst_clear_object (&self->streams);

  G_OBJECT_CLASS (kweb_append_pipeline_parent_class)->finalize (object);
}

static void
kweb_append_pipeline_class_init (KwebAppendPipelineClass * klass)
{
  GObjectClass *oclass = G_OBJECT_CLASS (klass);

  oclass->dispose = GST_DEBUG_FUNCPTR (kweb_append_pipeline_dispose);
  oclass->finalize = GST_DEBUG_FUNCPTR (kweb_append_pipeline_finalize);
}

KwebAppendPipeline *
kweb_append_pipeline_new (KwebAppendPipelineCallbacks * callbacks,
    gpointer user_data, GError ** error)
{
  kweb_mse_init_logging ();
  KwebAppendPipeline *self = g_object_new (KWEB_TYPE_APPEND_PIPELINE, NULL);
  GstStateChangeReturn started =
      gst_element_set_state (GST_ELEMENT (self->pipeline), GST_STATE_PLAYING);
  if (started != GST_STATE_CHANGE_SUCCESS) {
    GST_ERROR_OBJECT (self, "failed to start: %s",
        gst_state_change_return_get_name (started));
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "failed to start append pipeline");
    goto error;
  }
  if (callbacks) {
    self->callbacks.callbacks = *callbacks;
    self->callbacks.user_data = user_data;
  }
  if (!background_task_start (self->task)) {
    GST_ERROR_OBJECT (self, "failed to start background task");
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "failed to start append pipeline's background task");
    goto error;
  }
  return gst_object_ref_sink (self);
error:
  gst_clear_object (&self);
  return NULL;
}

/* kweb: an MP4 in pieces often says no length. The demuxer, asked for it when the header and
 * a first piece have gone through, says that piece's: a minute of video was two seconds long,
 * for good, and a jump past them went to their end. The length is the header's (the
 * standard's "initialization segment received", step 2), or there is none: so it is read
 * here, from a header that comes in one append, as pages append it. */
static gboolean
read_mp4_box (const guint8 ** data, gsize * size, guint32 * type,
    const guint8 ** body, gsize * body_size)
{
  if (*size < 8) {
    return FALSE;
  }
  guint64 length = GST_READ_UINT32_BE (*data);
  gsize head = 8;
  *type = GST_READ_UINT32_LE (*data + 4);
  if (length == 1) {
    if (*size < 16) {
      return FALSE;
    }
    length = GST_READ_UINT64_BE (*data + 8);
    head = 16;
  } else if (length == 0) {
    length = *size;
  }
  if (length < head || length > *size) {
    return FALSE;
  }
  *body = *data + head;
  *body_size = (gsize) length - head;
  *data += length;
  *size -= (gsize) length;
  return TRUE;
}

static GstClockTime
read_mp4_duration (const guint8 * moov, gsize size)
{
  guint32 type;
  const guint8 *body;
  gsize body_size;
  guint32 timescale = 0;
  guint64 whole = 0, in_pieces = 0;

  while (read_mp4_box (&moov, &size, &type, &body, &body_size)) {
    if (type == GST_MAKE_FOURCC ('m', 'v', 'h', 'd')) {
      if (body_size >= 32 && body[0] == 1) {
        timescale = GST_READ_UINT32_BE (body + 20);
        whole = GST_READ_UINT64_BE (body + 24);
      } else if (body_size >= 20 && body[0] == 0) {
        timescale = GST_READ_UINT32_BE (body + 12);
        whole = GST_READ_UINT32_BE (body + 16);
        if (whole == G_MAXUINT32) {
          whole = 0;
        }
      }
    } else if (type == GST_MAKE_FOURCC ('m', 'v', 'e', 'x')) {
      const guint8 *inner;
      gsize inner_size;
      while (read_mp4_box (&body, &body_size, &type, &inner, &inner_size)) {
        if (type != GST_MAKE_FOURCC ('m', 'e', 'h', 'd')) {
          continue;
        }
        if (inner_size >= 12 && inner[0] == 1) {
          in_pieces = GST_READ_UINT64_BE (inner + 4);
        } else if (inner_size >= 8 && inner[0] == 0) {
          in_pieces = GST_READ_UINT32_BE (inner + 4);
        }
      }
    }
  }
  guint64 duration = in_pieces != 0 ? in_pieces : whole;
  if (timescale == 0 || duration == 0 || duration == G_MAXUINT64) {
    return GST_CLOCK_TIME_NONE;
  }
  return gst_util_uint64_scale (duration, GST_SECOND, timescale);
}

static void
read_mp4_header (KwebAppendPipeline * self, GstBuffer * buffer)
{
  GstMapInfo map;
  if (!gst_buffer_map (buffer, &map, GST_MAP_READ)) {
    return;
  }
  const guint8 *data = map.data;
  gsize size = map.size;
  guint32 type;
  const guint8 *body;
  gsize body_size;
  /* (Other formats have no such box at their start.) */
  while (read_mp4_box (&data, &size, &type, &body, &body_size)) {
    if (type == GST_MAKE_FOURCC ('m', 'o', 'o', 'v')) {
      GST_OBJECT_LOCK (self);
      self->mp4_duration = read_mp4_duration (body, body_size);
      self->mp4_header_read = TRUE;
      GST_OBJECT_UNLOCK (self);
      break;
    }
  }
  gst_buffer_unmap (buffer, &map);
}

GstFlowReturn
kweb_append_pipeline_append (KwebAppendPipeline * self, GstBuffer * buffer)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), GST_FLOW_ERROR);
  read_mp4_header (self, buffer);
  GstFlowReturn push_result = gst_app_src_push_buffer (self->src, buffer);
  if (push_result != GST_FLOW_OK)
    return push_result;

  if (!gst_element_send_event (GST_ELEMENT_CAST (self->src),
          new_end_of_append_event ())) {
    GST_ERROR_OBJECT (self, "failed to push end-of-append event");
    return GST_FLOW_ERROR;
  }
  return GST_FLOW_OK;
}

GstFlowReturn
kweb_append_pipeline_eos (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), GST_FLOW_ERROR);
  return gst_app_src_end_of_stream (self->src);
}

gboolean
kweb_append_pipeline_stop (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), FALSE);

  GstElement *pipeline = GST_ELEMENT (self->pipeline);

  GstStateChangeReturn stopped =
      gst_element_set_state (pipeline, GST_STATE_NULL);
  if (stopped != GST_STATE_CHANGE_SUCCESS) {
    GST_ERROR_OBJECT (self, "failed to stop: %s",
        gst_state_change_return_get_name (stopped));
    return FALSE;
  }
  self->received_init_segment = FALSE;
  g_atomic_int_set (&self->encountered_error, FALSE);

  return TRUE;
}

gboolean
kweb_append_pipeline_reset (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), FALSE);

  GstElement *pipeline = GST_ELEMENT (self->pipeline);

  GstStateChangeReturn stopped =
      gst_element_set_state (pipeline, GST_STATE_READY);
  if (stopped != GST_STATE_CHANGE_SUCCESS) {
    GST_ERROR_OBJECT (self, "failed to stop: %s",
        gst_state_change_return_get_name (stopped));
    return FALSE;
  }

  background_task_stop (self->task);

  init_segment_finalize (&self->init_segment);
  gst_clear_object (&self->streams);
  g_array_free (self->tracks, TRUE);

  self->received_init_segment = FALSE;
  self->have_outstanding_samples = FALSE;
  self->mp4_header_read = FALSE;
  g_atomic_int_set (&self->encountered_error, FALSE);
  self->tracks = new_tracks_array ();
  init_segment_init (&self->init_segment);

  if (!background_task_start (self->task)) {
    GST_ERROR_OBJECT (self, "failed to start background task");
    return FALSE;
  }

  GstStateChangeReturn started =
      gst_element_set_state (pipeline, GST_STATE_PLAYING);
  if (started == GST_STATE_CHANGE_SUCCESS) {
    return TRUE;
  } else {
    GST_ERROR_OBJECT (self, "failed to start: %s",
        gst_state_change_return_get_name (started));
    return FALSE;
  }
}

/* kweb: what the demuxer has of a piece that never came to its end goes (the standard's
 * "reset parser state"), and nothing else: the tracks stay, and that there was a header.
 * The demuxer has forgotten the header, though: whoever appends next has to put it before
 * what is appended. Only with no append under way. */
gboolean
kweb_append_pipeline_restart (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), FALSE);

  GstElement *pipeline = GST_ELEMENT (self->pipeline);
  if (gst_element_set_state (pipeline, GST_STATE_READY) !=
      GST_STATE_CHANGE_SUCCESS) {
    GST_ERROR_OBJECT (self, "failed to stop");
    return FALSE;
  }
  background_task_stop (self->task);

  /* The demuxer's pads went with its state; their sinks would keep the names. */
  for (guint i = 0; i < n_tracks (self); i++) {
    GstElement *sink = GST_ELEMENT (index_track (self, i)->sink);
    gst_element_set_state (sink, GST_STATE_NULL);
    gst_bin_remove (GST_BIN (self->pipeline), sink);
  }
  GST_OBJECT_LOCK (self);
  g_array_free (self->tracks, TRUE);
  self->tracks = new_tracks_array ();
  gst_clear_object (&self->streams);
  self->have_outstanding_samples = FALSE;
  g_atomic_int_set (&self->encountered_error, FALSE);
  GST_OBJECT_UNLOCK (self);

  if (!background_task_start (self->task)) {
    GST_ERROR_OBJECT (self, "failed to start background task");
    return FALSE;
  }
  if (gst_element_set_state (pipeline, GST_STATE_PLAYING) !=
      GST_STATE_CHANGE_SUCCESS) {
    GST_ERROR_OBJECT (self, "failed to start");
    return FALSE;
  }
  return TRUE;
}

/* kweb: after this no thread of the append pipeline is running, and none calls back. For
 * its owner, which the callbacks are given: to let go of the pipeline was not enough, as
 * GObject holds it while one of its signals ("pad-added") is being answered, so that its
 * threads went on, with an owner that was gone. Not from one of those threads, and with
 * no lock held that a callback takes. */
void
kweb_append_pipeline_shutdown (KwebAppendPipeline * self)
{
  g_return_if_fail (KWEB_IS_APPEND_PIPELINE (self));

  /* (Not to NULL before the task has stopped: that flushes the bus, and with it the
   * message the task is stopped by.) */
  gst_element_set_state (GST_ELEMENT (self->pipeline), GST_STATE_READY);
  background_task_stop (self->task);
}

gsize
kweb_append_pipeline_n_tracks (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), 0);
  return n_tracks (self);
}

gboolean
kweb_append_pipeline_has_init_segment (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), FALSE);
  return self->received_init_segment;
}

GstClockTime
kweb_append_pipeline_get_duration (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), GST_CLOCK_TIME_NONE);
  if (self->received_init_segment) {
    return self->init_segment.duration;
  } else {
    return GST_CLOCK_TIME_NONE;
  }
}

GPtrArray *
kweb_append_pipeline_get_audio_tracks (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), NULL);
  if (self->received_init_segment) {
    return self->init_segment.audio_tracks;
  } else {
    return NULL;
  }
}

GPtrArray *
kweb_append_pipeline_get_text_tracks (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), NULL);
  if (self->received_init_segment) {
    return self->init_segment.text_tracks;
  } else {
    return NULL;
  }
}

GPtrArray *
kweb_append_pipeline_get_video_tracks (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), NULL);
  if (self->received_init_segment) {
    return self->init_segment.video_tracks;
  } else {
    return NULL;
  }
}

gboolean
kweb_append_pipeline_get_eos (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), FALSE);
  return gst_task_get_state (self->task->task) != GST_TASK_STARTED;
}

void
kweb_append_pipeline_fail (KwebAppendPipeline * self)
{
  g_return_if_fail (KWEB_IS_APPEND_PIPELINE (self));
  gst_bus_post (self->bus, gst_message_new_error (NULL, NULL, NULL));
}

gboolean
kweb_append_pipeline_get_failed (KwebAppendPipeline * self)
{
  g_return_val_if_fail (KWEB_IS_APPEND_PIPELINE (self), FALSE);
  return g_atomic_int_get (&self->encountered_error);
}
