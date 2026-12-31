/* GStreamer
 *
 * SPDX-License-Identifier: LGPL-2.1
 *
 * Copyright (C) 2013 Google Inc. All rights reserved.
 * Copyright (C) 2013 Orange
 * Copyright (C) 2013-2020 Apple Inc. All rights reserved.
 * Copyright (C) 2014 Sebastian Dröge <sebastian@centricular.com>
 * Copyright (C) 2015, 2016, 2017 Igalia, S.L
 * Copyright (C) 2015, 2016, 2017 Metrological Group B.V.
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

/**
 * SECTION:gstsourcebuffer
 * @title: KwebSourceBuffer
 * @short_description: Source Buffer
 * @include: mse/mse.h
 * @symbols:
 * - KwebSourceBuffer
 *
 * The Source Buffer is the primary means of data flow between an application
 * and the Media Source API. It represents a single timeline of media,
 * containing some combination of audio, video, and text tracks.
 * An application is responsible for feeding raw data into the Source Buffer
 * using kweb_source_buffer_append_buffer() and the Source Buffer will
 * asynchronously process the data into tracks of time-coded multimedia samples.
 *
 * The application as well as the associated playback component can then select
 * to play media from any subset of tracks across all Source Buffers of a Media
 * Source.
 *
 * A few control points are also provided to customize the behavior.
 *
 *  - #KwebSourceBuffer:append-mode controls how timestamps of processed samples are
 *  interpreted. They are either inserted in the timeline directly where the
 *  decoded media states they should, or inserted directly after the previously
 *  encountered sample.
 *
 *  - #KwebSourceBuffer:append-window-start / #KwebSourceBuffer:append-window-end
 *  control the planned time window where media from appended data can be added
 *  to the current timeline. Any samples outside that range may be ignored.
 *
 *  - #KwebSourceBuffer:timestamp-offset is added to the start time of any sample
 *  processed.
 *
 * Since: 1.24
 */

#ifdef HAVE_CONFIG_H
#include "config.h"
#endif

#include <kweb/mse/mse-enumtypes.h>
#include "gstsourcebuffer.h"
#include "gstsourcebuffer-private.h"

#include "gstmselogging-private.h"
#include "gstmsemediatype-private.h"
#include "gstmseeventqueue-private.h"

#include "gstappendpipeline-private.h"
#include "gstmediasource.h"
#include "gstmediasource-private.h"
#include "gstmediasourcesamplemap-private.h"
#include "gstmediasourcetrack-private.h"
#include "gstmediasourcetrackbuffer-private.h"
#include "gstsourcebufferlist-private.h"
#include "gstmsesrc.h"
#include "gstmsesrc-private.h"

#define g_array_new_ranges() \
  (g_array_new (TRUE, FALSE, sizeof (KwebMediaSourceRange)))

typedef struct
{
  KwebSourceBufferCallbacks callbacks;
  gpointer user_data;
} Callbacks;

typedef struct
{
  KwebSourceBuffer *parent;
  GstTask *task;
  GRecMutex lock;
  gboolean cancelled;
} AppendToBufferTask;

typedef struct
{
  GWeakRef parent;

  KwebMediaSourceTrack *track;
  KwebMediaSourceTrackBuffer *buffer;

  GstTask *task;
  GRecMutex lock;

  gboolean cancelled;
} TrackFeedTask;

typedef struct
{
  KwebSourceBuffer *parent;
  GHashTable *processed_samples;
  gboolean push_failed;
} TrackFeedAccumulator;

typedef struct
{
  const GstClockTime time;
  gboolean buffered;
} IsBufferedAccumulator;

typedef struct
{
  const GstClockTime start;
  const GstClockTime end;
  gboolean start_buffered;
  gboolean end_buffered;
} IsRangeBufferedAccumulator;

/**
 * KwebSourceBuffer:
 * Since: 1.24
 */
struct _KwebSourceBuffer
{
  GstObject parent_instance;

  KwebSourceBufferAppendMode append_mode;
  GstClockTime append_window_start;
  GstClockTime append_window_end;
  gchar *content_type;
  gboolean generate_timestamps;
  /* (kweb) Signed: a page may move its media back (hls.js does by the stream's first
   * time, -1.4 s for ffmpeg's MPEG-TS), where the library took none below 0. */
  GstClockTimeDiff timestamp_offset;
  gboolean updating;
  gboolean errored;
  gsize size_limit;
  gsize size;
  GstBuffer *pending_data;
  GCond pending_data_cond;
  /* kweb: whether what was appended is still on its way through the append
   * pipeline, see append_to_buffer_task_func. */
  GMutex append_in_flight_lock;
  GCond append_in_flight_cond;
  gboolean append_in_flight;
  AppendToBufferTask *append_to_buffer_task;
  KwebAppendPipeline *append_pipeline;
  /* kweb: held while the append pipeline is reset, started again or handed something,
   * by one thread at a time. Those wait for the pipeline's own threads, which take the
   * object's lock, the tracks' and the media source's: so this one is never taken with
   * any of them held, and never by a thread of the pipeline. */
  GMutex parser_lock;
  KwebMseEventQueue *event_queue;

  GMutex tracks_lock;
  GstClockTime seek_time;
  gboolean processed_init_segment;
  GHashTable *track_buffers;
  GHashTable *track_feeds;
  /* kweb: its media source let go of it: its feeds are not started again
   * (kweb_source_buffer_cancel_feeds). Under the tracks lock. */
  gboolean feeds_cancelled;

  Callbacks callbacks;
};

G_DEFINE_TYPE (KwebSourceBuffer, kweb_source_buffer, GST_TYPE_OBJECT);

enum
{
  PROP_0,

  PROP_APPEND_MODE,
  PROP_APPEND_WINDOW_START,
  PROP_APPEND_WINDOW_END,
  PROP_BUFFERED,
  PROP_CONTENT_TYPE,
  PROP_TIMESTAMP_OFFSET,
  PROP_UDPATING,

  N_PROPS,
};

typedef enum
{
  ON_UPDATE_START,
  ON_UPDATE,
  ON_UPDATE_END,
  ON_ERROR,
  ON_ABORT,

  N_SIGNALS,
} SourceBufferEvent;

typedef struct
{
  GstDataQueueItem item;
  SourceBufferEvent event;
} SourceBufferEventItem;

/* kweb: this was 16 MB (1 << 24), which is half a minute of video at the sizes
 * people watch: a player was told "full" over and over. Browsers keep about this. */
#define DEFAULT_BUFFER_SIZE (100 * 1024 * 1024)
#define DEFAULT_APPEND_MODE KWEB_SOURCE_BUFFER_APPEND_MODE_SEGMENTS

static GParamSpec *properties[N_PROPS];
static guint signals[N_SIGNALS];

static void call_received_init_segment (KwebSourceBuffer * self);
static void call_duration_changed (KwebSourceBuffer * self);
static void call_active_state_changed (KwebSourceBuffer * self);

static GArray *get_buffered_unlocked (KwebSourceBuffer * self);
static inline gboolean is_removed_unlocked (KwebSourceBuffer * self);
static void reset_parser_state (KwebSourceBuffer * self);
static void append_error (KwebSourceBuffer * self);

static void seek_track_buffer_unlocked (KwebMediaSourceTrack * track,
    KwebMediaSourceTrackBuffer * buffer, KwebSourceBuffer * self);
static void dispatch_event (SourceBufferEventItem * item, KwebSourceBuffer *
    self);
static void schedule_event_unlocked (KwebSourceBuffer * self,
    SourceBufferEvent event);
static void append_to_buffer_task_func (AppendToBufferTask * task);
static void append_to_buffer_task_start (AppendToBufferTask * task);
static void append_to_buffer_task_stop (AppendToBufferTask * task);
static AppendToBufferTask *append_to_buffer_task_new (KwebSourceBuffer * parent);
static void append_to_buffer_task_free (AppendToBufferTask * task);
static void track_feed_task (TrackFeedTask * feed);
static void clear_track_feed (TrackFeedTask * feed);
static void free_track_feed (TrackFeedTask * feed);
static void stop_track_feed (TrackFeedTask * feed);
static void start_track_feed (TrackFeedTask * feed);
static void reset_track_feed (TrackFeedTask * feed);
static TrackFeedTask *get_track_feed_unlocked (KwebSourceBuffer * self,
    KwebMediaSourceTrack * track);
static KwebMediaSourceTrackBuffer *get_track_buffer_unlocked (KwebSourceBuffer *
    self, KwebMediaSourceTrack * track);
static void add_track_feed_unlocked (KwebMediaSourceTrack * track,
    KwebMediaSourceTrackBuffer * track_buffer, KwebSourceBuffer * self);
static void add_track_buffer_unlocked (KwebMediaSourceTrack * track,
    KwebSourceBuffer * self);

static void on_duration_changed (KwebAppendPipeline * pipeline,
    gpointer user_data);
static void on_eos (KwebAppendPipeline * pipeline, KwebMediaSourceTrack * track,
    gpointer user_data);
static void on_error (KwebAppendPipeline * pipeline, gpointer user_data);
static void on_end_of_append (KwebAppendPipeline * pipeline, gpointer user_data);
static gsize compute_total_size_unlocked (KwebSourceBuffer * self);
static void on_new_sample (KwebAppendPipeline * pipeline,
    KwebMediaSourceTrack * track, GstSample * sample, gpointer user_data);
static void on_received_init_segment (KwebAppendPipeline * pipeline,
    gpointer user_data);

#define TRACKS_LOCK(b)   g_mutex_lock(&(b)->tracks_lock)
#define TRACKS_UNLOCK(b) g_mutex_unlock(&(b)->tracks_lock)

#define PARSER_LOCK(b)   g_mutex_lock(&(b)->parser_lock)
#define PARSER_UNLOCK(b) g_mutex_unlock(&(b)->parser_lock)

static inline KwebMediaSource *
get_media_source_unlocked (KwebSourceBuffer * self)
{
  GstObject *parent = GST_OBJECT_PARENT (self);
  if (parent == NULL) {
    return NULL;
  }
  return KWEB_MEDIA_SOURCE (gst_object_ref (parent));
}

static inline KwebMediaSource *
get_media_source (KwebSourceBuffer * self)
{
  return KWEB_MEDIA_SOURCE (gst_object_get_parent (GST_OBJECT (self)));
}

static void
clear_pending_data_unlocked (KwebSourceBuffer * self)
{
  gst_clear_buffer (&self->pending_data);
}

static GstBuffer *
take_pending_data_unlocked (KwebSourceBuffer * self)
{
  return g_steal_pointer (&self->pending_data);
}

static void
set_pending_data_unlocked (KwebSourceBuffer * self, GstBuffer * buffer)
{
  clear_pending_data_unlocked (self);
  self->pending_data = buffer;
}

KwebSourceBuffer *
kweb_source_buffer_new (const gchar * content_type, GstObject * parent,
    GError ** error)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (parent), NULL);
  g_return_val_if_fail (content_type != NULL, NULL);

  kweb_mse_init_logging ();

  KwebMediaSourceMediaType media_type = KWEB_MEDIA_SOURCE_MEDIA_TYPE_INIT;
  kweb_media_source_media_type_parse (&media_type, content_type);

  gboolean generate_timestamps = kweb_media_source_media_type_generates_timestamp
      (&media_type);
  kweb_media_source_media_type_reset (&media_type);

  KwebSourceBufferAppendMode append_mode = generate_timestamps
      ? KWEB_SOURCE_BUFFER_APPEND_MODE_SEQUENCE
      : KWEB_SOURCE_BUFFER_APPEND_MODE_SEGMENTS;

  KwebSourceBuffer *self = g_object_new (KWEB_TYPE_SOURCE_BUFFER, NULL);

  gst_object_set_parent (GST_OBJECT_CAST (self), parent);
  self->generate_timestamps = generate_timestamps;
  self->append_mode = append_mode;
  self->content_type = g_strdup (content_type);

  KwebAppendPipelineCallbacks callbacks = {
    .duration_changed = on_duration_changed,
    .eos = on_eos,
    .error = on_error,
    .end_of_append = on_end_of_append,
    .new_sample = on_new_sample,
    .received_init_segment = on_received_init_segment,
  };
  GError *append_pipeline_error = NULL;
  self->append_pipeline =
      kweb_append_pipeline_new (&callbacks, self, &append_pipeline_error);
  if (append_pipeline_error) {
    g_propagate_prefixed_error (error, append_pipeline_error,
        "failed to create source buffer");
    goto error;
  }

  return gst_object_ref_sink (self);
error:
  gst_clear_object (&self);
  return NULL;
}

KwebSourceBuffer *
kweb_source_buffer_new_with_callbacks (const gchar * content_type,
    GstObject * parent, KwebSourceBufferCallbacks * callbacks,
    gpointer user_data, GError ** error)
{
  g_return_val_if_fail (callbacks, NULL);

  GError *source_buffer_error = NULL;
  KwebSourceBuffer *self =
      kweb_source_buffer_new (content_type, parent, &source_buffer_error);
  if (source_buffer_error) {
    g_propagate_error (error, source_buffer_error);
    gst_clear_object (&self);
    return NULL;
  }
  self->callbacks.callbacks = *callbacks;
  self->callbacks.user_data = user_data;

  return self;
}

static void
kweb_source_buffer_constructed (GObject * object)
{
  KwebSourceBuffer *self = KWEB_SOURCE_BUFFER (object);

  append_to_buffer_task_start (self->append_to_buffer_task);

  G_OBJECT_CLASS (kweb_source_buffer_parent_class)->constructed (object);
}

static void
kweb_source_buffer_dispose (GObject * object)
{
  KwebSourceBuffer *self = (KwebSourceBuffer *) object;

  g_clear_pointer (&self->append_to_buffer_task, append_to_buffer_task_free);

  /* kweb: (see there: letting go of it did not end it always) */
  if (self->append_pipeline != NULL) {
    kweb_append_pipeline_shutdown (self->append_pipeline);
  }
  gst_clear_object (&self->append_pipeline);

  g_hash_table_remove_all (self->track_feeds);

  if (!is_removed_unlocked (self)) {
    KwebMediaSource *parent = get_media_source (self);
    kweb_media_source_remove_source_buffer (parent, self, NULL);
    gst_object_unref (parent);
  }

  gst_clear_object (&self->event_queue);

  G_OBJECT_CLASS (kweb_source_buffer_parent_class)->dispose (object);
}

static void
kweb_source_buffer_finalize (GObject * object)
{
  KwebSourceBuffer *self = (KwebSourceBuffer *) object;

  g_clear_pointer (&self->content_type, g_free);

  g_hash_table_unref (self->track_buffers);
  g_hash_table_unref (self->track_feeds);
  g_mutex_clear (&self->tracks_lock);
  g_mutex_clear (&self->parser_lock);
  g_mutex_clear (&self->append_in_flight_lock);
  g_cond_clear (&self->append_in_flight_cond);

  G_OBJECT_CLASS (kweb_source_buffer_parent_class)->finalize (object);
}

static void
kweb_source_buffer_get_property (GObject * object, guint prop_id, GValue * value,
    GParamSpec * pspec)
{
  KwebSourceBuffer *self = KWEB_SOURCE_BUFFER (object);

  switch (prop_id) {
    case PROP_APPEND_MODE:
      g_value_set_enum (value, kweb_source_buffer_get_append_mode (self));
      break;
    case PROP_APPEND_WINDOW_START:
      g_value_set_uint64 (value,
          kweb_source_buffer_get_append_window_start (self));
      break;
    case PROP_APPEND_WINDOW_END:
      g_value_set_uint64 (value,
          kweb_source_buffer_get_append_window_end (self));
      break;
    case PROP_BUFFERED:
      g_value_take_boxed (value, kweb_source_buffer_get_buffered (self, NULL));
      break;
    case PROP_CONTENT_TYPE:
      g_value_take_string (value, kweb_source_buffer_get_content_type (self));
      break;
    case PROP_TIMESTAMP_OFFSET:
      g_value_set_int64 (value, kweb_source_buffer_get_timestamp_offset (self));
      break;
    case PROP_UDPATING:
      g_value_set_boolean (value, kweb_source_buffer_get_updating (self));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
  }
}

static void
kweb_source_buffer_set_property (GObject * object, guint prop_id,
    const GValue * value, GParamSpec * pspec)
{
  KwebSourceBuffer *self = KWEB_SOURCE_BUFFER (object);

  switch (prop_id) {
    case PROP_APPEND_MODE:
      kweb_source_buffer_set_append_mode (self, g_value_get_enum (value), NULL);
      break;
    case PROP_CONTENT_TYPE:
      kweb_source_buffer_change_content_type (self,
          g_value_get_string (value), NULL);
      break;
    case PROP_TIMESTAMP_OFFSET:
      kweb_source_buffer_set_timestamp_offset (self,
          g_value_get_int64 (value), NULL);
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
  }
}

static void
kweb_source_buffer_class_init (KwebSourceBufferClass * klass)
{
  GObjectClass *oclass = G_OBJECT_CLASS (klass);

  oclass->constructed = GST_DEBUG_FUNCPTR (kweb_source_buffer_constructed);
  oclass->dispose = GST_DEBUG_FUNCPTR (kweb_source_buffer_dispose);
  oclass->finalize = GST_DEBUG_FUNCPTR (kweb_source_buffer_finalize);
  oclass->get_property = GST_DEBUG_FUNCPTR (kweb_source_buffer_get_property);
  oclass->set_property = GST_DEBUG_FUNCPTR (kweb_source_buffer_set_property);

  /**
   * KwebSourceBuffer:append-mode:
   *
   * Affects how timestamps of processed media segments are interpreted.
   * In %KWEB_SOURCE_BUFFER_APPEND_MODE_SEGMENTS, the start timestamp of a
   * processed media segment is used directly along with
   * #KwebSourceBuffer:timestamp-offset .
   * In %KWEB_SOURCE_BUFFER_APPEND_MODE_SEQUENCE, the timestamp of a
   * processed media segment is ignored and replaced with the end time of the
   * most recently appended segment.
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-mode)
   *
   * Since: 1.24
   */
  properties[PROP_APPEND_MODE] = g_param_spec_enum ("append-mode",
      "Append Mode",
      "Either Segments or Sequence",
      KWEB_TYPE_SOURCE_BUFFER_APPEND_MODE, DEFAULT_APPEND_MODE,
      G_PARAM_READWRITE | G_PARAM_STATIC_STRINGS);

  /**
   * KwebSourceBuffer:append-window-start:
   *
   * Any segments processed which end before this value will be ignored by this
   * Source Buffer.
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-appendwindowstart)
   *
   * Since: 1.24
   */
  properties[PROP_APPEND_WINDOW_START] =
      g_param_spec_uint64 ("append-window-start", "Append Window Start",
      "The timestamp representing the start of the append window", 0,
      GST_CLOCK_TIME_NONE, 0, G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  /**
   * KwebSourceBuffer:append-window-end:
   *
   * Any segments processed which have a start time greater than this value will
   * be ignored by this Source Buffer.
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-appendwindowend)
   *
   * Since: 1.24
   */
  properties[PROP_APPEND_WINDOW_END] = g_param_spec_uint64 ("append-window-end",
      "Append Window End",
      "The timestamp representing the end of the append window",
      0, GST_CLOCK_TIME_NONE, GST_CLOCK_TIME_NONE, G_PARAM_READABLE |
      G_PARAM_STATIC_STRINGS);

  /**
   * KwebSourceBuffer:buffered:
   *
   * The set of Time Intervals that have been loaded into the current Source
   * Buffer
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-buffered)
   *
   * Since: 1.24
   */
  properties[PROP_BUFFERED] = g_param_spec_boxed ("buffered",
      "Buffered Time Intervals",
      "The set of Time Intervals that have been loaded into"
      " the current Source Buffer", G_TYPE_ARRAY, G_PARAM_READABLE |
      G_PARAM_STATIC_STRINGS);

  /**
   * KwebSourceBuffer:content-type:
   *
   * The MIME content-type of the data stream
   *
   * Since: 1.24
   */
  properties[PROP_CONTENT_TYPE] = g_param_spec_string ("content-type",
      "Content Type",
      "The MIME content-type of the data stream", NULL,
      G_PARAM_READWRITE | G_PARAM_CONSTRUCT | G_PARAM_STATIC_STRINGS);

  /**
   * KwebSourceBuffer:timestamp-offset:
   *
   * The next media segment appended to the current Source Buffer will have its
   * start timestamp increased by this amount.
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-timestampoffset)
   *
   * Since: 1.24
   */
  properties[PROP_TIMESTAMP_OFFSET] = g_param_spec_int64 ("timestamp-offset",
      "Timestamp Offset",
      "The next media segment appended to the current Source Buffer"
      " will have its start timestamp increased by this amount",
      0, G_MAXINT64, 0, G_PARAM_READWRITE | G_PARAM_STATIC_STRINGS);

  /**
   * KwebSourceBuffer:updating:
   *
   * Whether the current source buffer is still asynchronously processing
   * previously issued commands.
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-updating)
   *
   * Since: 1.24
   */
  properties[PROP_UDPATING] = g_param_spec_boolean ("updating",
      "Updating",
      "Whether the current Source Buffer is still"
      " asynchronously processing previously issued commands",
      FALSE, G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  g_object_class_install_properties (oclass, N_PROPS, properties);

  /**
   * KwebSourceBuffer::on-update-start:
   * @self: The #KwebSourceBuffer that has just started updating
   *
   * Emitted when @self has begun to process data after a call to
   * kweb_source_buffer_append_buffer().
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-onupdatestart)
   *
   * Since: 1.24
   */
  signals[ON_UPDATE_START] = g_signal_new ("on-update-start",
      G_TYPE_FROM_CLASS (klass),
      G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);

  /**
   * KwebSourceBuffer::on-update:
   * @self: The #KwebSourceBuffer that has just updated
   *
   * Emitted when @self has successfully processed data after a call to
   * kweb_source_buffer_append_buffer().
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-onupdate)
   *
   * Since: 1.24
   */
  signals[ON_UPDATE] = g_signal_new ("on-update",
      G_TYPE_FROM_CLASS (klass),
      G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);

  /**
   * KwebSourceBuffer::on-update-end:
   * @self: The #KwebSourceBuffer that is no longer updating
   *
   * Emitted when @self is no longer in the updating state after a call to
   * kweb_source_buffer_append_buffer(). This can happen after a successful or
   * unsuccessful append.
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-onupdateend)
   *
   * Since: 1.24
   */
  signals[ON_UPDATE_END] = g_signal_new ("on-update-end",
      G_TYPE_FROM_CLASS (klass),
      G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);

  /**
   * KwebSourceBuffer::on-error:
   * @self: The #KwebSourceBuffer that has encountered an error
   *
   * Emitted when @self has encountered an error after a call to
   * kweb_source_buffer_append_buffer().
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-onerror)
   *
   * Since: 1.24
   */
  signals[ON_ERROR] = g_signal_new ("on-error",
      G_TYPE_FROM_CLASS (klass),
      G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);

  /**
   * KwebSourceBuffer::on-abort:
   * @self: The #KwebSourceBuffer that has been aborted.
   *
   * Emitted when @self was aborted after a call to kweb_source_buffer_abort().
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-onabort)
   *
   * Since: 1.24
   */
  signals[ON_ABORT] = g_signal_new ("on-abort",
      G_TYPE_FROM_CLASS (klass),
      G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);
}

static void
on_duration_changed (KwebAppendPipeline * pipeline, gpointer user_data)
{
  KwebSourceBuffer *self = KWEB_SOURCE_BUFFER (user_data);

  GST_OBJECT_LOCK (self);
  gboolean removed = is_removed_unlocked (self);
  GST_OBJECT_UNLOCK (self);

  if (removed) {
    return;
  }

  call_duration_changed (self);
}

static void
on_eos (KwebAppendPipeline * pipeline, KwebMediaSourceTrack * track,
    gpointer user_data)
{
  KwebSourceBuffer *self = KWEB_SOURCE_BUFFER (user_data);

  if (KWEB_IS_MEDIA_SOURCE_TRACK (track)) {
    TRACKS_LOCK (self);
    GST_DEBUG_OBJECT (self, "got EOS event on %" GST_PTR_FORMAT, track);
    KwebMediaSourceTrackBuffer *buffer = get_track_buffer_unlocked (self, track);
    kweb_media_source_track_buffer_eos (buffer);
    TRACKS_UNLOCK (self);
  }
}

static void
on_error (KwebAppendPipeline * pipeline, gpointer user_data)
{
  KwebSourceBuffer *self = KWEB_SOURCE_BUFFER (user_data);

  /* kweb: only said here, by a thread of the append pipeline. This reset the pipeline
   * itself, which waits for the pipeline's threads, and told the media source, all with
   * the source buffer's lock held: a page whose video went away at that moment held the
   * media source's lock and waited for this one, and both waited for ever. The append's
   * own task does it (append_to_buffer_task_func), at once if it waits. */
  on_end_of_append (pipeline, user_data);
  g_cond_signal (&self->pending_data_cond);
}

/* kweb: what was appended has gone through the append pipeline. */
static void
on_end_of_append (KwebAppendPipeline * pipeline, gpointer user_data)
{
  KwebSourceBuffer *self = KWEB_SOURCE_BUFFER (user_data);

  g_mutex_lock (&self->append_in_flight_lock);
  self->append_in_flight = FALSE;
  g_cond_broadcast (&self->append_in_flight_cond);
  g_mutex_unlock (&self->append_in_flight_lock);
}

static KwebMediaSourceTrackBuffer *
get_track_buffer_unlocked (KwebSourceBuffer * self, KwebMediaSourceTrack * track)
{
  g_return_val_if_fail (g_hash_table_contains (self->track_buffers, track),
      NULL);
  return g_hash_table_lookup (self->track_buffers, track);
}

static inline TrackFeedTask *
get_track_feed_unlocked (KwebSourceBuffer * self, KwebMediaSourceTrack * track)
{
  g_return_val_if_fail (g_hash_table_contains (self->track_feeds, track), NULL);
  return g_hash_table_lookup (self->track_feeds, track);
}

static void
add_track_buffer_unlocked (KwebMediaSourceTrack * track, KwebSourceBuffer * self)
{
  const gchar *id = kweb_media_source_track_get_id (track);
  if (g_hash_table_contains (self->track_buffers, track)) {
    GST_DEBUG_OBJECT (self, "already have a track buffer for track %s", id);
    return;
  }
  KwebMediaSourceTrackBuffer *buf = kweb_media_source_track_buffer_new ();
  g_hash_table_insert (self->track_buffers, track, buf);
  GST_DEBUG_OBJECT (self, "added track buffer for track %s", id);

  add_track_feed_unlocked (track, buf, self);
}

static void
add_track_feed_unlocked (KwebMediaSourceTrack * track,
    KwebMediaSourceTrackBuffer * track_buffer, KwebSourceBuffer * self)
{
  TrackFeedTask *feed = g_new0 (TrackFeedTask, 1);
  /* kweb: the feed is the task's, and is freed with it (free_track_feed). */
  GstTask *task = gst_task_new ((GstTaskFunction) track_feed_task, feed,
      (GDestroyNotify) free_track_feed);
  g_rec_mutex_init (&feed->lock);
  gst_task_set_lock (task, &feed->lock);
  const gchar *track_id = kweb_media_source_track_get_id (track);
  gchar *name = g_strdup_printf ("%s:%s", GST_OBJECT_NAME (self), track_id);
  g_object_set (task, "name", name, NULL);
  g_clear_pointer (&name, g_free);
  feed->task = task;
  feed->buffer = track_buffer;
  feed->track = gst_object_ref (track);
  g_weak_ref_init (&feed->parent, self);
  feed->cancelled = FALSE;
  g_hash_table_insert (self->track_feeds, track, feed);
}

/* kweb: the source buffer lets go of a feed. This freed the feed and its lock on the
 * spot, and the thread that does it is, more often than not, the feed's own: the
 * task holds the source buffer while it feeds, so once a page has let go of its
 * media source the task is the last to hold it, and the source buffer is disposed
 * of from inside the task's function, when a push fails because the player went.
 * GstTask then unlocked a lock in freed memory: nothing to see most times, a crash
 * when that memory had been given out again (Kite 1.0.3, which first freed the
 * players of pages that were left). Another thread's letting go at the moment the
 * task begins had the same end. So the task is only told to end here, and the feed
 * with its lock lives until the task is freed, which the task's thread holds off
 * until it has left the lock. */
static void
clear_track_feed (TrackFeedTask * feed)
{
  g_atomic_int_set (&feed->cancelled, TRUE);
  kweb_media_source_track_buffer_wake (feed->buffer);
  gst_task_stop (feed->task);
  /* (The feed may be gone with this.) */
  gst_object_unref (feed->task);
}

/* kweb: the task of a feed is freed, no thread is in it any more. */
static void
free_track_feed (TrackFeedTask * feed)
{
  g_rec_mutex_clear (&feed->lock);
  gst_object_unref (feed->track);
  g_weak_ref_clear (&feed->parent);
  g_free (feed);
}

static void
stop_track_feed (TrackFeedTask * feed)
{
  g_return_if_fail (feed != NULL);
  kweb_media_source_track_flush (feed->track);
  g_atomic_int_set (&feed->cancelled, TRUE);
  /* kweb: the task may be waiting for new data: it is woken (see there). */
  kweb_media_source_track_buffer_wake (feed->buffer);
  gst_task_join (feed->task);
}

static void
start_track_feed (TrackFeedTask * feed)
{
  g_return_if_fail (feed != NULL);
  g_atomic_int_set (&feed->cancelled, FALSE);
  kweb_media_source_track_resume (feed->track);
  gst_task_start (feed->task);
}

static void
reset_track_feed (TrackFeedTask * feed)
{
  stop_track_feed (feed);
  start_track_feed (feed);
}

static gboolean
is_within_append_window_unlocked (KwebSourceBuffer * self, GstSample * sample)
{
  GstBuffer *buffer = gst_sample_get_buffer (sample);
  GstClockTime start = GST_BUFFER_PTS (buffer);
  GstClockTime end = start + GST_BUFFER_DURATION (buffer);

  if (start < self->append_window_start) {
    return FALSE;
  }

  if (!GST_CLOCK_TIME_IS_VALID (self->append_window_end)) {
    return TRUE;
  }

  return end <= self->append_window_end;
}

static gboolean apply_timestamp_offset_unlocked (KwebSourceBuffer * self,
    GstSample * sample);

static void
on_new_sample (KwebAppendPipeline * pipeline, KwebMediaSourceTrack * track,
    GstSample * sample, gpointer user_data)
{
  KwebSourceBuffer *self = KWEB_SOURCE_BUFFER (user_data);

#ifndef G_DISABLE_CHECKS
  gboolean processed_init_segment =
      g_atomic_int_get (&self->processed_init_segment);
  g_return_if_fail (processed_init_segment);
#endif

  GST_OBJECT_LOCK (self);
  gboolean is_within_window = apply_timestamp_offset_unlocked (self, sample)
      && is_within_append_window_unlocked (self, sample);
  GST_OBJECT_UNLOCK (self);

  TRACKS_LOCK (self);
  if (is_within_window) {
    KwebMediaSourceTrackBuffer *track_buffer =
        get_track_buffer_unlocked (self, track);
    GST_TRACE_OBJECT (self, "new sample on %s with %" GST_PTR_FORMAT,
        kweb_media_source_track_get_id (track), gst_sample_get_buffer (sample));
    kweb_media_source_track_buffer_add (track_buffer, sample);
    TrackFeedTask *feed = get_track_feed_unlocked (self, track);
    if (!self->feeds_cancelled)
      start_track_feed (feed);
  }
  TRACKS_UNLOCK (self);
}

static void
call_received_init_segment (KwebSourceBuffer * self)
{
  /* kweb: the media source is held while it is called, and not called once it let go of
   * this source buffer: a page may hold that one longer (these three were given a
   * media source that was gone). */
  KwebSourceBufferCallbacks *callbacks = &self->callbacks.callbacks;
  KwebMediaSource *source = get_media_source (self);
  if (source == NULL) {
    return;
  }
  if (callbacks->received_init_segment) {
    callbacks->received_init_segment (self, source);
  }
  kweb_mse_let_go (source);
}

static void
call_duration_changed (KwebSourceBuffer * self)
{
  KwebSourceBufferCallbacks *callbacks = &self->callbacks.callbacks;
  KwebMediaSource *source = get_media_source (self);
  if (source == NULL) {
    return;
  }
  if (callbacks->duration_changed) {
    callbacks->duration_changed (self, source);
  }
  kweb_mse_let_go (source);
}

static void
call_active_state_changed (KwebSourceBuffer * self)
{
  KwebSourceBufferCallbacks *callbacks = &self->callbacks.callbacks;
  KwebMediaSource *source = get_media_source (self);
  if (source == NULL) {
    return;
  }
  if (callbacks->active_state_changed) {
    callbacks->active_state_changed (self, source);
  }
  kweb_mse_let_go (source);
}

static void
update_track_buffer_modes (KwebSourceBuffer * self)
{
  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->track_buffers);
  gboolean enabled =
      self->append_mode == KWEB_SOURCE_BUFFER_APPEND_MODE_SEQUENCE;
  for (gpointer value; g_hash_table_iter_next (&iter, NULL, &value);) {
    KwebMediaSourceTrackBuffer *buffer = KWEB_MEDIA_SOURCE_TRACK_BUFFER (value);
    kweb_media_source_track_buffer_process_init_segment (buffer, enabled);
    kweb_media_source_track_buffer_set_group_start (buffer,
        MAX (self->timestamp_offset, 0));
  }
}

/* (kweb) In "segments" mode the timestamp offset is added to each frame's times before
 * the append window looks at them (the standard's coded frame processing, step 1.5):
 * the library added it only in "sequence" mode. A frame moved before 0 is dropped, as
 * the window (which starts at 0 or later) would; a decode time moved below 0 is held
 * at 0. Before, hls.js with MPEG-TS played nothing: kaa.lt, 2026-12-12. */
static gboolean
apply_timestamp_offset_unlocked (KwebSourceBuffer * self, GstSample * sample)
{
  if (self->append_mode != KWEB_SOURCE_BUFFER_APPEND_MODE_SEGMENTS
      || self->timestamp_offset == 0) {
    return TRUE;
  }
  GstBuffer *buffer = gst_sample_get_buffer (sample);
  GstClockTime pts = GST_BUFFER_PTS (buffer);
  GstClockTime dts = GST_BUFFER_DTS (buffer);
  if (GST_CLOCK_TIME_IS_VALID (pts)) {
    GstClockTimeDiff moved = (GstClockTimeDiff) pts + self->timestamp_offset;
    if (moved < 0) {
      return FALSE;
    }
    GST_BUFFER_PTS (buffer) = (GstClockTime) moved;
  }
  if (GST_CLOCK_TIME_IS_VALID (dts)) {
    GstClockTimeDiff moved = (GstClockTimeDiff) dts + self->timestamp_offset;
    GST_BUFFER_DTS (buffer) = moved < 0 ? 0 : (GstClockTime) moved;
  }
  return TRUE;
}

static void
on_received_init_segment (KwebAppendPipeline * pipeline, gpointer user_data)
{
  KwebSourceBuffer *self = KWEB_SOURCE_BUFFER (user_data);
  GST_DEBUG_OBJECT (self, "got init segment, have duration %" GST_TIME_FORMAT,
      GST_TIME_ARGS (kweb_append_pipeline_get_duration (pipeline)));

  TRACKS_LOCK (self);

  if (g_atomic_int_compare_and_exchange (&self->processed_init_segment, FALSE,
          TRUE)) {
    GST_DEBUG_OBJECT (self, "processing first init segment");

    GPtrArray *audio_tracks = kweb_append_pipeline_get_audio_tracks (pipeline);
    GPtrArray *text_tracks = kweb_append_pipeline_get_text_tracks (pipeline);
    GPtrArray *video_tracks = kweb_append_pipeline_get_video_tracks (pipeline);

    g_ptr_array_foreach (audio_tracks, (GFunc) add_track_buffer_unlocked, self);
    g_ptr_array_foreach (text_tracks, (GFunc) add_track_buffer_unlocked, self);
    g_ptr_array_foreach (video_tracks, (GFunc) add_track_buffer_unlocked, self);
  }

  update_track_buffer_modes (self);

  TRACKS_UNLOCK (self);

  call_received_init_segment (self);
  call_active_state_changed (self);
}

static guint
track_buffer_hash (KwebMediaSourceTrack * track)
{
  return g_str_hash (kweb_media_source_track_get_id (track));
}

static gboolean
track_buffer_equal (KwebMediaSourceTrack * a, KwebMediaSourceTrack * b)
{
  return g_str_equal (kweb_media_source_track_get_id (a),
      kweb_media_source_track_get_id (b));
}

static void
kweb_source_buffer_init (KwebSourceBuffer * self)
{

  self->append_mode = DEFAULT_APPEND_MODE;
  self->append_window_start = 0;
  self->append_window_end = GST_CLOCK_TIME_NONE;
  self->content_type = NULL;
  self->timestamp_offset = 0;
  self->updating = FALSE;
  self->errored = FALSE;
  self->size_limit = DEFAULT_BUFFER_SIZE;
  self->size = 0;
  self->pending_data = NULL;
  g_cond_init (&self->pending_data_cond);
  g_mutex_init (&self->append_in_flight_lock);
  g_cond_init (&self->append_in_flight_cond);
  self->append_in_flight = FALSE;
  self->processed_init_segment = FALSE;
  self->event_queue =
      kweb_mse_event_queue_new ((KwebMseEventQueueCallback) dispatch_event, self);

  self->append_to_buffer_task = append_to_buffer_task_new (self);
  self->track_buffers = g_hash_table_new_full ((GHashFunc) track_buffer_hash,
      (GEqualFunc) track_buffer_equal, NULL, gst_object_unref);
  g_mutex_init (&self->tracks_lock);
  g_mutex_init (&self->parser_lock);

  self->track_feeds = g_hash_table_new_full (g_direct_hash, g_direct_equal,
      NULL, (GDestroyNotify) clear_track_feed);
  self->seek_time = 0;
  self->callbacks.callbacks.duration_changed = NULL;
  self->callbacks.user_data = NULL;
}

static inline gboolean
is_removed_unlocked (KwebSourceBuffer * self)
{
  GstObject *parent = GST_OBJECT_PARENT (self);
  if (parent == NULL) {
    return TRUE;
  }

  KwebMediaSource *source = KWEB_MEDIA_SOURCE (parent);
  KwebSourceBufferList *buffers = kweb_media_source_get_source_buffers (source);
  gboolean removed = !kweb_source_buffer_list_contains (buffers, self);

  gst_object_unref (buffers);

  return removed;
}

static inline gboolean
is_updating (KwebSourceBuffer * self)
{
  return g_atomic_int_get (&self->updating);
}

static inline void
set_updating (KwebSourceBuffer * self)
{
  g_atomic_int_set (&self->updating, TRUE);
}

static inline void
clear_updating (KwebSourceBuffer * self)
{
  g_atomic_int_set (&self->updating, FALSE);
}

static inline gboolean
is_errored (KwebSourceBuffer * self)
{
  return g_atomic_int_get (&self->errored);
}

static inline void
set_errored (KwebSourceBuffer * self)
{
  g_atomic_int_set (&self->errored, TRUE);
}

static inline void
clear_errored (KwebSourceBuffer * self)
{
  g_atomic_int_set (&self->errored, FALSE);
}

static inline gboolean
is_ended_unlocked (KwebSourceBuffer * self)
{
  if (is_removed_unlocked (self)) {
    return TRUE;
  }

  KwebMediaSource *source = get_media_source_unlocked (self);
  gboolean ended = kweb_media_source_get_ready_state (source) ==
      KWEB_MEDIA_SOURCE_READY_STATE_ENDED;

  gst_object_unref (source);

  return ended;
}

static void
open_parent_unlocked (KwebSourceBuffer * self)
{
  g_return_if_fail (!is_removed_unlocked (self));
  KwebMediaSource *source = get_media_source_unlocked (self);
  kweb_media_source_open (source);
  gst_object_unref (source);
}

/**
 * kweb_source_buffer_get_append_mode:
 * @self: #KwebSourceBuffer instance
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-mode)
 *
 * Returns: The current #KwebSourceBufferAppendMode
 * Since: 1.24
 */
KwebSourceBufferAppendMode
kweb_source_buffer_get_append_mode (KwebSourceBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), DEFAULT_APPEND_MODE);
  GST_OBJECT_LOCK (self);
  KwebSourceBufferAppendMode append_mode = self->append_mode;
  GST_OBJECT_UNLOCK (self);

  return append_mode;
}

/**
 * kweb_source_buffer_set_append_mode:
 * @self: #KwebSourceBuffer instance
 * @mode: #KwebSourceBufferAppendMode the desired Append Mode
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Changes the Append Mode of @self. This influences what timestamps will be
 * assigned to media processed by this Source Buffer. In Segment mode, the
 * timestamps in each segment determine the position of each sample after it
 * is processed. In Sequence mode, the timestamp of each processed sample is
 * generated based on the end of the most recently processed segment.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-mode)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_source_buffer_set_append_mode (KwebSourceBuffer * self,
    KwebSourceBufferAppendMode mode, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);

  GST_OBJECT_LOCK (self);

  if (is_removed_unlocked (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "buffer is removed");
    goto error;
  }

  if (is_updating (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "buffer is still updating");
    goto error;
  }

  if (self->generate_timestamps && mode ==
      KWEB_SOURCE_BUFFER_APPEND_MODE_SEGMENTS) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_TYPE,
        "cannot change to segments mode while generate timestamps is active");
    goto error;
  }

  if (is_ended_unlocked (self)) {
    open_parent_unlocked (self);
  }

  self->append_mode = mode;

  GST_OBJECT_UNLOCK (self);

  g_object_notify_by_pspec (G_OBJECT (self), properties[PROP_APPEND_MODE]);

  return TRUE;

error:
  GST_OBJECT_UNLOCK (self);
  return FALSE;
}

/**
 * kweb_source_buffer_get_append_window_start:
 * @self: #KwebSourceBuffer instance
 *
 * Returns the current append window start time. Any segment processed that ends
 * earlier than this value will be ignored.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-appendwindowstart)
 *
 * Returns: The current Append Window start time as a #GstClockTime
 * Since: 1.24
 */
GstClockTime
kweb_source_buffer_get_append_window_start (KwebSourceBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), GST_CLOCK_TIME_NONE);

  GST_OBJECT_LOCK (self);
  GstClockTime append_window_start = self->append_window_start;
  GST_OBJECT_UNLOCK (self);

  return append_window_start;
}

/**
 * kweb_source_buffer_set_append_window_start:
 * @self: #KwebSourceBuffer instance
 * @start: the append window start
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Modifies the current append window start of @self. If successful, samples
 * processed after setting this value that end before this point will be
 * ignored.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-appendwindowstart)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_source_buffer_set_append_window_start (KwebSourceBuffer * self,
    GstClockTime start, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);

  GST_OBJECT_LOCK (self);

  if (is_removed_unlocked (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "append window start cannot be set on source buffer "
        "with no media source");
    goto error;
  }

  if (is_updating (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "append window start cannot be set on source buffer while updating");
    goto error;
  }

  /* kweb: the test was turned round (start <= end refused): every start was refused,
   * 0 too, which Shaka Player sets before any append. */
  if (!GST_CLOCK_TIME_IS_VALID (start) || start >= self->append_window_end) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_TYPE,
        "append window start must be between zero and append window end");
    goto error;
  }

  self->append_window_start = start;

  GST_OBJECT_UNLOCK (self);

  g_object_notify_by_pspec (G_OBJECT (self),
      properties[PROP_APPEND_WINDOW_START]);

  return TRUE;

error:
  GST_OBJECT_UNLOCK (self);
  return FALSE;
}

/**
 * kweb_source_buffer_get_append_window_end:
 * @self: #KwebSourceBuffer instance
 *
 * Returns the current append window end time. Any segment processed that starts
 * after this value will be ignored.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-appendwindowend)
 *
 * Returns: The current Append Window end time as a #GstClockTime
 * Since: 1.24
 */
GstClockTime
kweb_source_buffer_get_append_window_end (KwebSourceBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), GST_CLOCK_TIME_NONE);

  GST_OBJECT_LOCK (self);
  GstClockTime append_window_end = self->append_window_end;
  GST_OBJECT_UNLOCK (self);

  return append_window_end;
}

/**
 * kweb_source_buffer_set_append_window_end:
 * @self: #KwebSourceBuffer instance
 * @end: the append window end
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Modifies the current append window end of @self. If successful, samples
 * processed after setting this value that start after this point will be
 * ignored.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-appendwindowend)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_source_buffer_set_append_window_end (KwebSourceBuffer * self,
    GstClockTime end, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);

  GST_OBJECT_LOCK (self);

  if (is_removed_unlocked (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "append window end cannot be set on source buffer "
        "with no media source");
    goto error;
  }

  if (is_updating (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "append window end cannot be set on source buffer while updating");
    goto error;
  }

  if (end <= self->append_window_start) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_TYPE,
        "append window end must be after append window start");
    goto error;
  }

  self->append_window_end = end;

  GST_OBJECT_UNLOCK (self);

  g_object_notify_by_pspec (G_OBJECT (self),
      properties[PROP_APPEND_WINDOW_END]);

  return TRUE;

error:
  GST_OBJECT_UNLOCK (self);
  return FALSE;
}

static gboolean
get_intersection (KwebMediaSourceRange * a, KwebMediaSourceRange * b,
    KwebMediaSourceRange * intersection)
{
  g_return_val_if_fail (a != NULL, FALSE);
  g_return_val_if_fail (b != NULL, FALSE);
  g_return_val_if_fail (intersection != NULL, FALSE);
  KwebMediaSourceRange range = {
    .start = MAX (a->start, b->start),
    .end = MIN (a->end, b->end),
  };
  if (range.start >= range.end) {
    return FALSE;
  }
  *intersection = range;
  return TRUE;
}

static GArray *
intersect_ranges (KwebMediaSourceRange * a, KwebMediaSourceRange * a_end,
    KwebMediaSourceRange * b, KwebMediaSourceRange * b_end)
{
  GArray *intersection = g_array_new_ranges ();
  while (a < a_end && b < b_end) {
    KwebMediaSourceRange range;
    if (!get_intersection (a, b, &range)) {
      if (a->end < b->end) {
        a++;
      } else {
        b++;
      }
      continue;
    }

    if (a->end < b->end) {
      a++;
    } else {
      b++;
    }

    g_array_append_val (intersection, range);
  }
  return intersection;
}

static inline gboolean
contributes_to_buffered (KwebMediaSourceTrack * track)
{
  switch (kweb_media_source_track_get_track_type (track)) {
    case KWEB_MEDIA_SOURCE_TRACK_TYPE_AUDIO:
    case KWEB_MEDIA_SOURCE_TRACK_TYPE_VIDEO:
      return TRUE;
    default:
      return FALSE;
  }
}

/**
 * kweb_source_buffer_get_buffered:
 * @self: #KwebSourceBuffer instance
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Returns a sequence of #KwebMediaSourceRange values representing which segments
 * of @self are buffered in memory.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-buffered)
 *
 * Returns: (transfer full) (element-type KwebMediaSourceRange): a #GArray of #KwebMediaSourceRange values.
 * Since: 1.24
 */
GArray *
kweb_source_buffer_get_buffered (KwebSourceBuffer * self, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), NULL);

  TRACKS_LOCK (self);
  GArray *buffered = get_buffered_unlocked (self);
  TRACKS_UNLOCK (self);
  return buffered;
}

static GArray *
get_buffered_unlocked (KwebSourceBuffer * self)
{
  GHashTableIter iter;
  GArray *buffered = NULL;
  g_hash_table_iter_init (&iter, self->track_buffers);
  for (gpointer key, value; g_hash_table_iter_next (&iter, &key, &value);) {
    KwebMediaSourceTrack *track = KWEB_MEDIA_SOURCE_TRACK (key);
    KwebMediaSourceTrackBuffer *buffer = KWEB_MEDIA_SOURCE_TRACK_BUFFER (value);
    if (!contributes_to_buffered (track)) {
      continue;
    }
    GArray *current_ranges = kweb_media_source_track_buffer_get_ranges (buffer);
    if (buffered == NULL) {
      buffered = current_ranges;
      continue;
    }
    GArray *intersection = intersect_ranges (
        (KwebMediaSourceRange *) buffered->data,
        ((KwebMediaSourceRange *) buffered->data) + buffered->len,
        (KwebMediaSourceRange *) current_ranges->data,
        ((KwebMediaSourceRange *) current_ranges->data) + current_ranges->len);
    g_array_unref (buffered);
    buffered = intersection;
  }

  if (buffered == NULL) {
    return g_array_new_ranges ();
  } else {
    return buffered;
  }
}

/**
 * kweb_source_buffer_get_content_type:
 * @self: #KwebSourceBuffer instance
 *
 * Returns the current content type of @self.
 *
 * Returns: (transfer full): a string representing the content type
 * Since: 1.24
 */
gchar *
kweb_source_buffer_get_content_type (KwebSourceBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), NULL);

  GST_OBJECT_LOCK (self);
  gchar *content_type = g_strdup (self->content_type);
  GST_OBJECT_UNLOCK (self);

  return content_type;
}

/**
 * kweb_source_buffer_change_content_type:
 * @self: #KwebSourceBuffer instance
 * @type: (transfer none): the desired content type
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Attempts to change the content type of @self to @type. Any new data appended
 * to the Source Buffer must be of the supplied @type afterward.
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_source_buffer_change_content_type (KwebSourceBuffer * self,
    const gchar * type, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);

  if (type == NULL || g_strcmp0 (type, "") == 0) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_TYPE,
        "content type must not be empty");
    return FALSE;
  }

  GST_OBJECT_LOCK (self);

  if (is_removed_unlocked (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "content type cannot be set on source buffer with no media source");
    goto error;
  }

  if (is_updating (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "content type cannot be set on source buffer that is updating");
    goto error;
  }

  g_set_error (error,
      KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_NOT_SUPPORTED,
      "content type cannot be changed");

error:
  GST_OBJECT_UNLOCK (self);
  return FALSE;
}

/**
 * kweb_source_buffer_remove:
 * @self: #KwebSourceBuffer instance
 * @start: The beginning timestamp of data to remove
 * @end: The end timestamp of data to remove
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Attempts to remove any parsed data between @start and @end from @self.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-remove)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_source_buffer_remove (KwebSourceBuffer * self, GstClockTime start,
    GstClockTime end, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);

  /* kweb: this did nothing, and said nothing: a page that removes what it has played
   * to make room (as players do when told the buffer is full) waited for ever for
   * the removal to be done. The frames go, in whole groups as the track buffers keep
   * them; the events of a removal follow. */
  GST_OBJECT_LOCK (self);
  if (is_removed_unlocked (self) || is_updating (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "source buffer is removed or still updating");
    GST_OBJECT_UNLOCK (self);
    return FALSE;
  }
  if (GST_CLOCK_TIME_IS_VALID (end) && end <= start) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_TYPE,
        "the end of a removal is not after its start");
    GST_OBJECT_UNLOCK (self);
    return FALSE;
  }
  /* (One that has ended goes on, as with an append: the page takes it for open.) */
  if (is_ended_unlocked (self)) {
    open_parent_unlocked (self);
  }

  set_updating (self);
  schedule_event_unlocked (self, ON_UPDATE_START);

  TRACKS_LOCK (self);
  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->track_buffers);
  for (gpointer value; g_hash_table_iter_next (&iter, NULL, &value);) {
    KwebMediaSourceTrackBuffer *buffer = value;
    kweb_media_source_track_buffer_remove_range (buffer, start, end);
  }
  self->size = compute_total_size_unlocked (self);
  TRACKS_UNLOCK (self);

  clear_updating (self);
  schedule_event_unlocked (self, ON_UPDATE);
  schedule_event_unlocked (self, ON_UPDATE_END);
  GST_OBJECT_UNLOCK (self);

  return TRUE;
}

/**
 * kweb_source_buffer_get_timestamp_offset:
 * @self: #KwebSourceBuffer instance
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-timestampoffset)
 *
 * Returns: The current timestamp offset as a #GstClockTime
 * Since: 1.24
 */
GstClockTimeDiff
kweb_source_buffer_get_timestamp_offset (KwebSourceBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);

  GST_OBJECT_LOCK (self);
  GstClockTimeDiff timestamp_offset = self->timestamp_offset;
  GST_OBJECT_UNLOCK (self);

  return timestamp_offset;
}

/**
 * kweb_source_buffer_set_timestamp_offset:
 * @self: #KwebSourceBuffer instance
 * @offset: The new timestamp offset
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Attempt to set the timestamp offset of @self. Any media processed after this
 * value is set will have this value added to its start time.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-timestampoffset)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_source_buffer_set_timestamp_offset (KwebSourceBuffer * self,
    GstClockTimeDiff offset, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);

  GST_OBJECT_LOCK (self);

  if (is_removed_unlocked (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "source buffer is removed");
    goto error;
  }
  if (is_updating (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "source buffer is still updating");
    goto error;
  }
  if (is_ended_unlocked (self)) {
    open_parent_unlocked (self);
  }
  TRACKS_LOCK (self);
  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->track_buffers);
  for (gpointer value; g_hash_table_iter_next (&iter, NULL, &value);) {
    KwebMediaSourceTrackBuffer *buffer = value;
    kweb_media_source_track_buffer_set_group_start (buffer, MAX (offset, 0));
  }
  TRACKS_UNLOCK (self);

  self->timestamp_offset = offset;

  GST_OBJECT_UNLOCK (self);

  g_object_notify_by_pspec (G_OBJECT (self), properties[PROP_TIMESTAMP_OFFSET]);

  return TRUE;

error:
  GST_OBJECT_UNLOCK (self);
  return FALSE;
}

/**
 * kweb_source_buffer_get_updating:
 * @self: #KwebSourceBuffer instance
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-updating)
 *
 * Returns: Whether @self is currently adding or removing media content.
 * Since: 1.24
 */
gboolean
kweb_source_buffer_get_updating (KwebSourceBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);
  return is_updating (self);
}

static gsize
compute_total_size_unlocked (KwebSourceBuffer * self)
{
  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->track_buffers);
  gsize total_size = 0;
  for (gpointer value; g_hash_table_iter_next (&iter, NULL, &value);) {
    KwebMediaSourceTrackBuffer *buffer = value;
    total_size += kweb_media_source_track_buffer_get_storage_size (buffer);
  }
  return total_size;
}

static gboolean
will_overflow_unlocked (KwebSourceBuffer * self, gsize bytes)
{
  gsize total = compute_total_size_unlocked (self);
  return total + bytes > self->size_limit;
}

static void
evict_coded_frames_unlocked (KwebSourceBuffer * self, gsize space_required,
    gsize size_limit, GstClockTime position, GstClockTime duration)
{
  if (!will_overflow_unlocked (self, space_required)) {
    return;
  }

  if (!GST_CLOCK_TIME_IS_VALID (position)) {
    GST_ERROR_OBJECT (self, "invalid position, cannot delete anything");
    return;
  }

  GstClockTime min_distance_from_position = GST_SECOND * 5;
  GstClockTime max_dts = position > min_distance_from_position ?
      position - min_distance_from_position : 0;

  GST_DEBUG_OBJECT (self, "position=%" GST_TIMEP_FORMAT
      ", attempting removal from 0 to %" GST_TIMEP_FORMAT, &position, &max_dts);

  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->track_buffers);
  for (gpointer value; g_hash_table_iter_next (&iter, NULL, &value);) {
    KwebMediaSourceTrackBuffer *buffer = value;
    kweb_media_source_track_buffer_remove_range (buffer, 0, max_dts);
  }
  self->size = compute_total_size_unlocked (self);

  GST_DEBUG_OBJECT (self, "capacity=%" G_GSIZE_FORMAT "/%" G_GSIZE_FORMAT
      "(%" G_GSIZE_FORMAT "%%)", self->size, self->size_limit,
      self->size * 100 / size_limit);
}

/* kweb: with no lock held (see parser_lock). */
static void
reset_parser_state (KwebSourceBuffer * self)
{
  PARSER_LOCK (self);
  gboolean reset = kweb_append_pipeline_reset (self->append_pipeline);
  PARSER_UNLOCK (self);

  GST_OBJECT_LOCK (self);
  clear_pending_data_unlocked (self);
  if (reset) {
    clear_errored (self);
  } else {
    set_errored (self);
  }
  GST_OBJECT_UNLOCK (self);
}

/* kweb: with no lock held: the media source is told once this source buffer's is given
 * back, as whoever holds the media source's may be waiting for it. */
static void
append_error (KwebSourceBuffer * self)
{
  reset_parser_state (self);

  KwebMediaSource *source = NULL;
  GST_OBJECT_LOCK (self);
  clear_updating (self);
  if (!is_removed_unlocked (self)) {
    schedule_event_unlocked (self, ON_ERROR);
    schedule_event_unlocked (self, ON_UPDATE_END);
    source = get_media_source_unlocked (self);
  }
  GST_OBJECT_UNLOCK (self);

  if (source != NULL) {
    kweb_media_source_end_of_stream (source, KWEB_MEDIA_SOURCE_EOS_ERROR_DECODE,
        NULL);
    kweb_mse_let_go (source);
  }
}

static void
append_successful_unlocked (KwebSourceBuffer * self, gboolean ended)
{
  clear_updating (self);
  schedule_event_unlocked (self, ON_UPDATE);
  schedule_event_unlocked (self, ON_UPDATE_END);
}

static gboolean
encountered_bad_bytes_unlocked (KwebSourceBuffer * self)
{
  return kweb_append_pipeline_get_failed (self->append_pipeline);
}

static GstBuffer *
await_pending_data_unlocked (KwebSourceBuffer * self)
{
  if (self->pending_data == NULL) {
    guint64 deadline = g_get_monotonic_time () + G_TIME_SPAN_SECOND;
    g_cond_wait_until (&self->pending_data_cond, GST_OBJECT_GET_LOCK (self),
        deadline);
  }
  return take_pending_data_unlocked (self);
}

static AppendToBufferTask *
append_to_buffer_task_new (KwebSourceBuffer * parent)
{
  AppendToBufferTask *task = g_new0 (AppendToBufferTask, 1);
  g_rec_mutex_init (&task->lock);
  task->parent = parent;
  task->task =
      gst_task_new ((GstTaskFunction) append_to_buffer_task_func, task, NULL);
  task->cancelled = FALSE;
  gst_task_set_lock (task->task, &task->lock);
  return task;
}

static void
append_to_buffer_task_free (AppendToBufferTask * task)
{
  append_to_buffer_task_stop (task);
  gst_task_join (task->task);
  gst_clear_object (&task->task);
  g_rec_mutex_clear (&task->lock);
  task->parent = NULL;
  g_free (task);
}

static void
append_to_buffer_task_start (AppendToBufferTask * task)
{
  gchar *name = g_strdup_printf ("%s:append", GST_OBJECT_NAME (task->parent));
  g_object_set (task->task, "name", name, NULL);
  gst_task_start (task->task);
  g_free (name);
}

static void
append_to_buffer_task_stop (AppendToBufferTask * task)
{
  gst_task_stop (task->task);
  g_atomic_int_set (&task->cancelled, TRUE);
  g_cond_signal (&task->parent->pending_data_cond);
  /* kweb */
  g_mutex_lock (&task->parent->append_in_flight_lock);
  g_cond_broadcast (&task->parent->append_in_flight_cond);
  g_mutex_unlock (&task->parent->append_in_flight_lock);
}

static void
append_to_buffer_task_func (AppendToBufferTask * task)
{
  KwebSourceBuffer *self = task->parent;
  if (g_atomic_int_get (&task->cancelled)) {
    GST_LOG_OBJECT (task->task, "task is done");
    append_to_buffer_task_stop (task);
    return;
  }

  GST_OBJECT_LOCK (self);

  GstBuffer *pending_data = await_pending_data_unlocked (self);

  if (is_removed_unlocked (self)) {
    append_successful_unlocked (self, TRUE);
    gst_clear_buffer (&pending_data);
    goto done;
  }

  if (encountered_bad_bytes_unlocked (self)) {
    GST_OBJECT_UNLOCK (self);
    gst_clear_buffer (&pending_data);
    append_error (self);
    return;
  }

  /* kweb: marked by who appended it: it is not what the source buffer's type says. */
  if (GST_IS_BUFFER (pending_data)
      && GST_BUFFER_FLAG_IS_SET (pending_data, GST_BUFFER_FLAG_CORRUPTED)) {
    GST_OBJECT_UNLOCK (self);
    gst_clear_buffer (&pending_data);
    append_error (self);
    return;
  }

  if (!GST_IS_BUFFER (pending_data)) {
    /* kweb: this said "update" and "update end" here, once a second for as long as
     * nothing was appended: a page counted appends it had not made as done. */
    GST_TRACE_OBJECT (self, "no pending data");
    goto done;
  }

  /* (kweb: without the lock from here, see parser_lock) */
  GST_OBJECT_UNLOCK (self);

  g_mutex_lock (&self->append_in_flight_lock);
  self->append_in_flight = TRUE;
  g_mutex_unlock (&self->append_in_flight_lock);

  PARSER_LOCK (self);
  GstFlowReturn result = kweb_append_pipeline_append (self->append_pipeline,
      pending_data);
  PARSER_UNLOCK (self);

  if (result != GST_FLOW_OK) {
    GST_ERROR_OBJECT (self, "failed to append: %s", gst_flow_get_name (result));
    append_error (self);
    return;
  }

  /* kweb: the append is done when what was appended has gone through the append
   * pipeline and its frames are in the track buffers, not when it was handed to the
   * pipeline: a page that looks at `buffered` when told "update end" has to find what
   * it appended there. Not for ever: a pipeline that says nothing is not to hold up
   * the source buffer. */
  g_mutex_lock (&self->append_in_flight_lock);
  gint64 deadline = g_get_monotonic_time () + 5 * G_TIME_SPAN_SECOND;
  while (self->append_in_flight && !g_atomic_int_get (&task->cancelled)) {
    if (!g_cond_wait_until (&self->append_in_flight_cond,
            &self->append_in_flight_lock, deadline)) {
      GST_WARNING_OBJECT (self, "an append did not come through in time");
      break;
    }
  }
  self->append_in_flight = FALSE;
  g_mutex_unlock (&self->append_in_flight_lock);

  /* (Nobody waits for the outcome of an append whose source buffer goes.) */
  if (g_atomic_int_get (&task->cancelled)) {
    return;
  }
  if (encountered_bad_bytes_unlocked (self)) {
    /* It failed on the way (on_error). */
    append_error (self);
    return;
  }

  GST_OBJECT_LOCK (self);

  if (!is_updating (self)) {
    /* It was given up. */
    goto done;
  }

  append_successful_unlocked (self, is_ended_unlocked (self));

done:
  GST_OBJECT_UNLOCK (self);
}

static gboolean
track_feed_fold (const GValue * item, TrackFeedAccumulator * acc,
    TrackFeedTask * feed)
{
  if (g_atomic_int_get (&feed->cancelled)) {
    return FALSE;
  }
  KwebSourceBuffer *self = acc->parent;

  KwebMediaSourceCodedFrameGroup *group =
      gst_value_get_media_source_coded_frame_group (item);
  if (group == NULL) {
    return FALSE;
  }

  for (GList * it = group->samples; it != NULL; it = g_list_next (it)) {
    GstSample *sample = GST_SAMPLE (it->data);
    if (!g_hash_table_add (acc->processed_samples, gst_sample_ref (sample))) {
      continue;
    }
    if (!kweb_media_source_track_push (feed->track, sample)) {
      g_hash_table_remove (acc->processed_samples, sample);
      GST_LOG_OBJECT (self, "%s: failed to push sample to track",
          kweb_media_source_track_get_id (feed->track));
      acc->push_failed = TRUE;
      return FALSE;
    }
  }

  return TRUE;
}

static gint
clip_to_seek_time_dts (const GValue * a, const GValue * b)
{
  KwebMediaSourceCodedFrameGroup *group =
      gst_value_get_media_source_coded_frame_group (a);
  GstClockTime start_dts = g_value_get_uint64 (b);
  return group != NULL && start_dts > group->end;
}

static void
track_feed_task (TrackFeedTask * feed)
{
  KwebSourceBuffer *self = g_weak_ref_get (&feed->parent);
  if (self == NULL) {
    gst_task_stop (feed->task);
    return;
  }
  KwebMediaSourceTrack *track = feed->track;
  KwebMediaSourceTrackBuffer *buffer = feed->buffer;
  GstClockTime time = self->seek_time;
  const gchar *track_id = kweb_media_source_track_get_id (track);

  GST_DEBUG_OBJECT (self, "%s: feed starting@%" GST_TIMEP_FORMAT, track_id,
      &time);

  TrackFeedAccumulator acc = {
    .parent = self,
    .processed_samples = g_hash_table_new_full (g_direct_hash, g_direct_equal,
        (GDestroyNotify) gst_sample_unref, NULL),
    .push_failed = FALSE,
  };
  GValue start_dts_value = G_VALUE_INIT;
  g_value_init (&start_dts_value, G_TYPE_UINT64);
  g_value_set_uint64 (&start_dts_value, time);
  /* kweb: every frame there is was gone through four times a second, new ones or not:
   * with an hour of a video there, a good part of a processor. Only when frames have come
   * or gone since they were last gone through to the end. */
  gboolean fed_all = FALSE;
  guint32 fed_cookie = 0;
  while (TRUE) {
    gboolean eos = kweb_media_source_track_buffer_is_eos (buffer);
    guint32 cookie = kweb_media_source_track_buffer_get_cookie (buffer);
    if (!fed_all || cookie != fed_cookie) {
      GstIterator *it = kweb_media_source_track_buffer_iter_samples (buffer);
      it = gst_iterator_filter (it, (GCompareFunc) clip_to_seek_time_dts,
          &start_dts_value);
      fed_all = gst_iterator_fold (it, (GstIteratorFoldFunction) track_feed_fold,
          (GValue *) & acc, feed) == GST_ITERATOR_DONE;
      fed_cookie = cookie;
      g_clear_pointer (&it, gst_iterator_free);
    }

    if (acc.push_failed) {
      gst_task_stop (feed->task);
      break;
    }

    /* (Frames that came or went meanwhile break the pass off: then there is another.) */
    if (eos && fed_all) {
      GST_DEBUG_OBJECT (self, "%s: enqueued all %u samples", track_id,
          g_hash_table_size (acc.processed_samples));
      kweb_media_source_track_push_eos (track);
      GST_DEBUG_OBJECT (self, "%s: marked EOS", track_id);
      gst_task_stop (feed->task);
      break;
    }

    if (g_atomic_int_get (&feed->cancelled)) {
      GST_DEBUG_OBJECT (self, "feed is cancelled, stopping task");
      gst_task_stop (feed->task);
      break;
    }

    GST_TRACE_OBJECT (self, "%s: resume after %u samples",
        track_id, g_hash_table_size (acc.processed_samples));
    /* kweb: this waited a second, and a seek waits for this task to see that it is
     * cancelled: a seek took a second for every track that had been fed all there
     * was, before it began. So the wait ends when the task is cancelled. It was
     * first made short instead, a fiftieth of a second: a track that had been fed
     * all there was then went through all its frames fifty times a second, half a
     * percent of a processor for each such track. A quarter of a second now, which
     * is how late new data is fed at worst when its signal came between this task's
     * look and its wait. */
    gint64 deadline = g_get_monotonic_time () + G_TIME_SPAN_SECOND / 4;
    kweb_media_source_track_buffer_await_new_data_or_cancel (buffer, deadline,
        &feed->cancelled);
  }
  g_clear_pointer (&acc.processed_samples, g_hash_table_unref);
  g_value_unset (&start_dts_value);
  gst_clear_object (&self);
}

static void
dispatch_event (SourceBufferEventItem * item, KwebSourceBuffer * self)
{
  g_signal_emit (self, signals[item->event], 0);
}

static void
schedule_event_unlocked (KwebSourceBuffer * self, SourceBufferEvent event)
{
  g_return_if_fail (event < N_SIGNALS);
  if (is_removed_unlocked (self)) {
    return;
  }
  SourceBufferEventItem item = {
    .item = {.destroy = g_free,.visible = TRUE,.size = 1,.object = NULL},
    .event = event,
  };
  kweb_mse_event_queue_push (self->event_queue, g_memdup2 (&item,
          sizeof (SourceBufferEventItem)));
}

static void
schedule_append_to_buffer_task (KwebSourceBuffer * self)
{
  g_cond_signal (&self->pending_data_cond);
}

/**
 * kweb_source_buffer_append_buffer:
 * @self: #KwebSourceBuffer instance
 * @buf: (transfer full):The media data to append
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Schedules the bytes inside @buf to be processed by @self. When it is possible
 * to accept the supplied data, it will be processed asynchronously and fill in
 * the track buffers for playback purposes.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-appendbuffer)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_source_buffer_append_buffer (KwebSourceBuffer * self, GstBuffer * buf,
    GError ** error)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);
  g_return_val_if_fail (GST_IS_BUFFER (buf), FALSE);

  /* kweb: the media source is asked where it is before this takes its own locks. It
   * was asked with them held, and the media source's lock is one that others hold
   * while they wait for these (a seek did): both waited for ever. */
  GstClockTime position = GST_CLOCK_TIME_NONE;
  GstClockTime duration = GST_CLOCK_TIME_NONE;
  KwebMediaSource *parent =
      (KwebMediaSource *) gst_object_get_parent (GST_OBJECT (self));
  if (parent != NULL) {
    position = kweb_media_source_get_position (parent);
    duration = kweb_media_source_get_duration (parent);
    gst_object_unref (parent);
  }

  GST_OBJECT_LOCK (self);
  TRACKS_LOCK (self);

  if (is_removed_unlocked (self) || is_updating (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "source buffer is removed or still updating");
    goto error;
  }

  if (is_errored (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "source buffer has encountered error");
    goto error;
  }

  if (is_ended_unlocked (self)) {
    open_parent_unlocked (self);
  }

  gsize buffer_size = gst_buffer_get_size (buf);

  evict_coded_frames_unlocked (self, buffer_size, self->size_limit, position,
      duration);

  if (will_overflow_unlocked (self, buffer_size)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_QUOTA_EXCEEDED,
        "buffer is full");
    goto error;
  }

  g_return_val_if_fail (self->pending_data == NULL, FALSE);

  set_pending_data_unlocked (self, buf);
  set_updating (self);

  schedule_event_unlocked (self, ON_UPDATE_START);
  schedule_append_to_buffer_task (self);

  TRACKS_UNLOCK (self);
  GST_OBJECT_UNLOCK (self);
  return TRUE;

error:
  TRACKS_UNLOCK (self);
  GST_OBJECT_UNLOCK (self);
  gst_clear_buffer (&buf);
  return FALSE;
}

/**
 * kweb_source_buffer_abort:
 * @self: #KwebSourceBuffer instance
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Attempts to end any processing of the currently pending data and reset the
 * media parser.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebuffer-abort)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_source_buffer_abort (KwebSourceBuffer * self, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);
  if (kweb_append_pipeline_eos (self->append_pipeline) == GST_FLOW_OK) {
    return TRUE;
  } else {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "failed to abort source buffer");
    return FALSE;
  }
}

/* kweb: `abort()` after half a segment. kweb_source_buffer_abort ends the append pipeline,
 * for good; without anything, the next segment was taken for the other half, which ended
 * the stream with a decode error. See kweb_append_pipeline_restart. */
gboolean
kweb_source_buffer_restart_parser (KwebSourceBuffer * self, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);

  GST_OBJECT_LOCK (self);
  gboolean busy = is_removed_unlocked (self) || is_updating (self);
  GST_OBJECT_UNLOCK (self);
  /* (Without the lock, which the pipeline's threads take when they say something.) */
  gboolean restarted = FALSE;
  if (!busy) {
    PARSER_LOCK (self);
    restarted = kweb_append_pipeline_restart (self->append_pipeline);
    PARSER_UNLOCK (self);
  }
  if (!restarted) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        busy ? "source buffer is removed or still updating" :
        "failed to restart the parser");
    return FALSE;
  }
  return TRUE;
}

gboolean
kweb_source_buffer_has_init_segment (KwebSourceBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), FALSE);
  return kweb_append_pipeline_has_init_segment (self->append_pipeline);
}

static gboolean
is_buffered_fold (const GValue * item, IsBufferedAccumulator * acc,
    KwebSourceBuffer * self)
{
  KwebMediaSourceCodedFrameGroup *group =
      gst_value_get_media_source_coded_frame_group (item);
  if (group == NULL) {
    acc->buffered = FALSE;
    return FALSE;
  }
  GstClockTime start = group->start;
  GstClockTime end = group->end;
  if (acc->time < start) {
    GST_TRACE_OBJECT (self, "position precedes group start, done");
    acc->buffered = FALSE;
    return FALSE;
  }
  if (acc->time >= start && acc->time < end) {
    GST_TRACE_OBJECT (self, "position is within group, done");
    acc->buffered = TRUE;
    return FALSE;
  }
  return TRUE;
}

static gboolean
is_buffered_unlocked (KwebSourceBuffer * self, GstClockTime time)
{
  gboolean buffered = TRUE;
  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->track_buffers);
  for (gpointer key, value;
      buffered && g_hash_table_iter_next (&iter, &key, &value);) {
    KwebMediaSourceTrack *track = key;
    if (!kweb_media_source_track_get_active (track)) {
      continue;
    }
    KwebMediaSourceTrackBuffer *track_buffer = value;
    IsBufferedAccumulator acc = {
      .time = time,
      .buffered = FALSE,
    };
    GstIterator *it = kweb_media_source_track_buffer_iter_samples (track_buffer);
    gst_iterator_fold (it, (GstIteratorFoldFunction) is_buffered_fold,
        (GValue *) & acc, self);
    g_clear_pointer (&it, gst_iterator_free);
    buffered = acc.buffered;
  }
  return buffered;
}

/* kweb: whether the source buffer has media from `start` to `end`, by the ranges it
 * says it has (`buffered`), as the standard has it. The two functions below went by
 * the frames one by one instead: a time was only "buffered" inside a frame, and a
 * stream whose frames do not say how long they are (Opus in WebM; they are taken to
 * be a sixtieth of a second then) has a gap after each. The playback position was
 * never in a frame of such a stream, and its page was never told it can play. */
static gboolean
is_within_buffered_unlocked (KwebSourceBuffer * self, GstClockTime start,
    GstClockTime end)
{
  GArray *ranges = get_buffered_unlocked (self);
  gboolean within = FALSE;
  for (guint i = 0; i < ranges->len && !within; i++) {
    KwebMediaSourceRange *range = &g_array_index (ranges, KwebMediaSourceRange, i);
    within = range->start <= start && end <= range->end;
  }
  g_array_unref (ranges);
  return within;
}

gboolean
kweb_source_buffer_is_buffered (KwebSourceBuffer * self, GstClockTime time)
{
  TRACKS_LOCK (self);
  /* (Not at the very end of a range: there is nothing to play from there.) */
  gboolean buffered = is_within_buffered_unlocked (self, time, time + 1);
  TRACKS_UNLOCK (self);
  return buffered;
}

static gboolean
is_range_buffered_fold (const GValue * item, IsRangeBufferedAccumulator * acc,
    KwebSourceBuffer * self)
{
  KwebMediaSourceCodedFrameGroup *group =
      gst_value_get_media_source_coded_frame_group (item);
  if (group == NULL) {
    return FALSE;
  }
  GstClockTime buffer_start = group->start;
  GstClockTime buffer_end = group->end;

  GstClockTime start = acc->start;
  GstClockTime end = acc->end;

  if (!acc->start_buffered) {
    if (start < buffer_start) {
      GST_TRACE_OBJECT (self, "start position precedes buffer start, done");
      return FALSE;
    }
    if (start >= buffer_start && start < buffer_end) {
      GST_TRACE_OBJECT (self, "start position is within buffer, checking end");
      acc->start_buffered = TRUE;
      return TRUE;
    }
  } else {
    if (end < buffer_start) {
      GST_TRACE_OBJECT (self, "end position precedes buffer start, done");
      return FALSE;
    }
    if (end <= buffer_end) {
      GST_TRACE_OBJECT (self, "end position is within buffer, done");
      acc->end_buffered = TRUE;
      return FALSE;
    }
  }

  return TRUE;
}

gboolean
kweb_source_buffer_is_range_buffered (KwebSourceBuffer * self, GstClockTime start,
    GstClockTime end)
{
  /* kweb: see is_within_buffered_unlocked. */
  if (TRUE) {
    TRACKS_LOCK (self);
    gboolean within = is_within_buffered_unlocked (self, start, end);
    TRACKS_UNLOCK (self);
    return within;
  }

  GHashTableIter iter;
  gboolean buffered = TRUE;
  TRACKS_LOCK (self);
  g_hash_table_iter_init (&iter, self->track_buffers);
  for (gpointer key, value;
      buffered && g_hash_table_iter_next (&iter, &key, &value);) {
    KwebMediaSourceTrack *track = key;
    if (!kweb_media_source_track_get_active (track)) {
      continue;
    }
    KwebMediaSourceTrackBuffer *track_buffer = value;
    IsRangeBufferedAccumulator acc = {
      .start = start,
      .end = end,
      .start_buffered = FALSE,
      .end_buffered = FALSE,
    };
    GstIterator *it = kweb_media_source_track_buffer_iter_samples (track_buffer);
    gst_iterator_fold (it, (GstIteratorFoldFunction) is_range_buffered_fold,
        (GValue *) & acc, self);
    g_clear_pointer (&it, gst_iterator_free);
    buffered = acc.end_buffered;
  }
  TRACKS_UNLOCK (self);
  return buffered;
}

GstClockTime
kweb_source_buffer_get_duration (KwebSourceBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), GST_CLOCK_TIME_NONE);
  return kweb_append_pipeline_get_duration (self->append_pipeline);
}

/* kweb: a source buffer its media source lets go of (removed, or emptied out when the
 * media source is detached from its player) has its feeds told to end. A feed holds
 * the source buffer while it runs, and with a stream that is not ended (YouTube's
 * are not while they play) it runs for ever, waiting a quarter of a second at a time
 * for more: the source buffer was never disposed of, which is what ends its feeds,
 * and every video a page had played kept its append pipeline, its feeds and their
 * threads to the end of the process. Told to end, a feed lets go of the source
 * buffer, and whoever lets go last disposes of it, which frees the feeds. */
void
kweb_source_buffer_cancel_feeds (KwebSourceBuffer * self)
{
  g_return_if_fail (KWEB_IS_SOURCE_BUFFER (self));
  g_mutex_lock (&self->tracks_lock);
  self->feeds_cancelled = TRUE;
  GHashTableIter iter;
  gpointer value;
  g_hash_table_iter_init (&iter, self->track_feeds);
  while (g_hash_table_iter_next (&iter, NULL, &value)) {
    TrackFeedTask *feed = value;
    g_atomic_int_set (&feed->cancelled, TRUE);
    kweb_media_source_track_buffer_wake (feed->buffer);
    gst_task_stop (feed->task);
  }
  g_mutex_unlock (&self->tracks_lock);
}

void
kweb_source_buffer_teardown (KwebSourceBuffer * self)
{
  reset_parser_state (self);
  GST_OBJECT_LOCK (self);
  clear_updating (self);
  GST_OBJECT_UNLOCK (self);
  /* kweb: the append's task need not wait for what was given up. */
  on_end_of_append (self->append_pipeline, self);
}

GPtrArray *
kweb_source_buffer_get_all_tracks (KwebSourceBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (self), NULL);

  GPtrArray *tracks = g_ptr_array_new ();

  GPtrArray *audio_tracks = kweb_append_pipeline_get_audio_tracks
      (self->append_pipeline);
  GPtrArray *text_tracks = kweb_append_pipeline_get_text_tracks
      (self->append_pipeline);
  GPtrArray *video_tracks = kweb_append_pipeline_get_video_tracks
      (self->append_pipeline);

  if (audio_tracks) {
    g_ptr_array_extend (tracks, audio_tracks, NULL, NULL);
  }
  if (text_tracks) {
    g_ptr_array_extend (tracks, text_tracks, NULL, NULL);
  }
  if (video_tracks) {
    g_ptr_array_extend (tracks, video_tracks, NULL, NULL);
  }

  return tracks;
}

static void
seek_track_buffer_unlocked (KwebMediaSourceTrack * track,
    KwebMediaSourceTrackBuffer * buffer, KwebSourceBuffer * self)
{
  TrackFeedTask *feed = get_track_feed_unlocked (self, track);

  const gchar *track_id = kweb_media_source_track_get_id (track);
  GST_DEBUG_OBJECT (self, "%s: seeking", track_id);
  /* kweb: not one its media source let go of (kweb_source_buffer_cancel_feeds). */
  if (self->feeds_cancelled) {
    stop_track_feed (feed);
    return;
  }
  reset_track_feed (feed);
  GST_DEBUG_OBJECT (self, "%s: restarted track feed", track_id);
}

void
kweb_source_buffer_seek (KwebSourceBuffer * self, GstClockTime time)
{
  g_return_if_fail (KWEB_IS_SOURCE_BUFFER (self));
  g_return_if_fail (GST_CLOCK_TIME_IS_VALID (time));

  TRACKS_LOCK (self);
  self->seek_time = time;
  g_hash_table_foreach (self->track_buffers,
      (GHFunc) seek_track_buffer_unlocked, self);
  TRACKS_UNLOCK (self);
}

gboolean
kweb_source_buffer_get_active (KwebSourceBuffer * self)
{
  gboolean active = FALSE;
  GHashTableIter iter;

  TRACKS_LOCK (self);
  g_hash_table_iter_init (&iter, self->track_buffers);
  for (gpointer key; !active && g_hash_table_iter_next (&iter, &key, NULL);) {
    KwebMediaSourceTrack *track = KWEB_MEDIA_SOURCE_TRACK (key);
    active |= kweb_media_source_track_get_active (track);
  }
  TRACKS_UNLOCK (self);

  return active;
}
