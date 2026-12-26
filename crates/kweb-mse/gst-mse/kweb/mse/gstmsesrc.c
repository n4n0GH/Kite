/* GStreamer
 *
 * SPDX-License-Identifier: LGPL-2.1
 *
 * Copyright (C) 2009, 2010 Sebastian Dröge <sebastian.droege@collabora.co.uk>
 * Copyright (C) 2013, 2022, 2023 Collabora Ltd.
 * Copyright (C) 2013 Orange
 * Copyright (C) 2014, 2015 Sebastian Dröge <sebastian@centricular.com>
 * Copyright (C) 2015, 2016, 2018, 2019, 2020, 2021 Igalia, S.L
 * Copyright (C) 2015, 2016, 2018, 2019, 2020, 2021 Metrological Group B.V.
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
 * SECTION:gstmsesrc
 * @title: KwebMseSrc
 * @short_description: Source Element for Media Source playback
 *
 * #KwebMseSrc is a source Element that interacts with a #KwebMediaSource to
 * consume #GstSample<!-- -->s processed by the Media Source and supplies them
 * to the containing #GstPipeline. In the perspective of the Media Source API,
 * this element fulfills the basis of the Media Element's role relating to
 * working with a Media Source. The remaining responsibilities are meant to be
 * fulfilled by the application and #GstPlay can be used to satisfy many of
 * them.
 *
 * Once added to a Pipeline, this element should be attached to a Media Source
 * using kweb_media_source_attach().
 *
 * Since: 1.24
 */

#ifdef HAVE_CONFIG_H
#include "config.h"
#endif

#include <gst/gst.h>
#include <gst/base/base.h>

#include <kweb/mse/mse-enumtypes.h>
#include "gstmsesrc.h"
#include "gstmsesrc-private.h"

#include "gstmselogging-private.h"
#include "gstmseeventqueue-private.h"

#include "gstmediasource.h"
#include "gstmediasource-private.h"
#include "gstmediasourcetrack-private.h"
#include "gstsourcebuffer.h"
#include "gstsourcebuffer-private.h"

#define DEFAULT_POSITION 0
#define DEFAULT_DURATION GST_CLOCK_TIME_NONE
#define DEFAULT_READY_STATE KWEB_MSE_SRC_READY_STATE_HAVE_NOTHING
#define DECODE_ERROR "decode error"
#define NETWORK_ERROR "network error"

enum
{
  PROP_0,

  PROP_POSITION,
  PROP_DURATION,
  PROP_READY_STATE,

  PROP_N_AUDIO,
  PROP_N_TEXT,
  PROP_N_VIDEO,

  N_PROPS,
};

enum
{
  /* kweb: these were 5 and 50 seconds. A page is told it can play when there is
   * that much ahead, and players keep less than 50 seconds ahead: they were never
   * told they could play through. */
  THRESHOLD_FUTURE_DATA = GST_SECOND * 1,
  /* (3 seconds, as in Firefox. It was 8: a live stream with less in reserve never had
   * enough for `autoplay`, and never began.) */
  THRESHOLD_ENOUGH_DATA = GST_SECOND * 3,
  /* kweb: a second ahead is asked for only once playback has run dry (`ran_dry`). While it
   * plays, what the decoder keeps back (decoder_delay) and this much more, as the state is
   * looked at ten times a second; to begin, a little more still. */
  THRESHOLD_MARGIN = GST_MSECOND * 150,
  THRESHOLD_TO_BEGIN = GST_MSECOND * 200,
};

static GParamSpec *properties[N_PROPS];

static GstStaticPadTemplate kweb_mse_src_template =
GST_STATIC_PAD_TEMPLATE ("src_%s", GST_PAD_SRC, GST_PAD_SOMETIMES,
    GST_STATIC_CAPS_ANY);

typedef struct
{
  GWeakRef parent;
  GstTask *task;
  GRecMutex mutex;
} ReadyStateUpdateTask;

/**
 * KwebMseSrcPad:
 *
 * Since: 1.24
 */
struct _KwebMseSrcPad
{
  GstPad base;

  GstStream *stream;
  KwebMediaSourceTrack *track;
  GstCaps *most_recent_caps;
  GstSegment segment;

  gboolean sent_stream_collection;
  gboolean sent_stream_start;
  gboolean sent_initial_caps;
  gboolean does_need_segment;

  GCond linked_or_flushing_cond;
  GMutex linked_or_flushing_lock;
  gboolean flushing;

  /* kweb: what downstream refused, to be tried again, and how often in a row it
   * has refused. The task's own; others touch them only while the task is stopped. */
  GstMiniObject *held;
  guint refusals;

  /* kweb: where the task is to go on (kweb_mse_src_start_at), or none. With the lock
   * above. */
  GstClockTime sent_to;
};

#define MEDIA_SOURCE_LOCK(a) g_mutex_lock (&(a)->media_source_lock)
#define MEDIA_SOURCE_UNLOCK(a) g_mutex_unlock (&(a)->media_source_lock)

#define STREAMS_LOCK(a) (g_mutex_lock (&a->streams_lock))
#define STREAMS_UNLOCK(a) (g_mutex_unlock (&a->streams_lock))

#define LINKED_OR_FLUSHING_LOCK(a) (g_mutex_lock (&a->linked_or_flushing_lock))
#define LINKED_OR_FLUSHING_UNLOCK(a) (g_mutex_unlock (&a->linked_or_flushing_lock))
#define LINKED_OR_FLUSHING_SIGNAL(a) (g_cond_signal (&a->linked_or_flushing_cond))
#define LINKED_OR_FLUSHING_WAIT(a) \
  (g_cond_wait (&a->linked_or_flushing_cond, &a->linked_or_flushing_lock))

#define FLOW_COMBINER_LOCK(a) (g_mutex_lock (&a->flow_combiner_lock))
#define FLOW_COMBINER_UNLOCK(a) (g_mutex_unlock (&a->flow_combiner_lock))

G_DEFINE_TYPE (KwebMseSrcPad, kweb_mse_src_pad, GST_TYPE_PAD);

static gboolean pad_activate_mode (KwebMseSrcPad * pad, GstObject * parent,
    GstPadMode mode, gboolean active);

static GstPadLinkReturn pad_linked (KwebMseSrcPad * pad, KwebMseSrc * parent,
    GstPad * sink);
static gboolean pad_event (KwebMseSrcPad * pad, KwebMseSrc * parent,
    GstEvent * event);
static gboolean pad_query (KwebMseSrcPad * pad, GstObject * parent,
    GstQuery * query);
static void pad_task (KwebMseSrcPad * pad);

static ReadyStateUpdateTask *ready_state_update_task_new (KwebMseSrc * parent);
static void ready_state_update_task_free (ReadyStateUpdateTask * task);
static void ready_state_update_task_gone (ReadyStateUpdateTask * task);
static void ready_state_update_task_func (ReadyStateUpdateTask * task);
static void ready_state_update_task_start (ReadyStateUpdateTask * task);
static void ready_state_update_task_stop (ReadyStateUpdateTask * task);
static void ready_state_update_task_join (ReadyStateUpdateTask * task);

static const gchar *
mse_src_ready_state_name (KwebMseSrcReadyState state)
{
  return kweb_mse_enum_value_nick (kweb_mse_src_ready_state_get_type (), state);
}

static GstPad *
kweb_mse_src_pad_new (KwebMediaSourceTrack * track, GstStream * stream,
    guint id, GstClockTime start, gdouble rate)
{
  gchar *name = g_strdup_printf ("src_%u", id);
  KwebMseSrcPad *self = g_object_new (KWEB_TYPE_MSE_SRC_PAD, "name", name,
      "direction", GST_PAD_SRC, NULL);
  g_free (name);
  self->stream = stream;
  self->track = track;
  self->segment.start = start;
  /* kweb: all of the segment, as a seek sets it. Only the start was set, which was
   * enough while a new pad's start was always 0; an element that goes on where
   * another stopped (kweb_mse_src_attach_at) starts elsewhere. */
  self->segment.time = start;
  self->segment.position = start;
  self->segment.rate = rate;

  return GST_PAD (self);
}

static void
kweb_mse_src_pad_init (KwebMseSrcPad * self)
{
  gst_segment_init (&self->segment, GST_FORMAT_TIME);
  self->sent_stream_collection = FALSE;
  self->sent_stream_start = FALSE;
  self->sent_initial_caps = FALSE;
  self->does_need_segment = TRUE;
  self->flushing = FALSE;
  self->sent_to = GST_CLOCK_TIME_NONE;
  g_mutex_init (&self->linked_or_flushing_lock);
  g_cond_init (&self->linked_or_flushing_cond);

  gst_pad_set_activatemode_function (GST_PAD (self),
      (GstPadActivateModeFunction) pad_activate_mode);
  gst_pad_set_link_function (GST_PAD (self), (GstPadLinkFunction) pad_linked);
  gst_pad_set_event_function (GST_PAD (self), (GstPadEventFunction) pad_event);
  gst_pad_set_query_function (GST_PAD (self), (GstPadQueryFunction) pad_query);
}

static void
kweb_mse_src_pad_finalize (GObject * object)
{
  KwebMseSrcPad *self = KWEB_MSE_SRC_PAD (object);

  gst_clear_caps (&self->most_recent_caps);
  gst_clear_mini_object (&self->held);
  g_mutex_clear (&self->linked_or_flushing_lock);
  g_cond_clear (&self->linked_or_flushing_cond);

  G_OBJECT_CLASS (kweb_mse_src_pad_parent_class)->finalize (object);
}

static void
kweb_mse_src_pad_class_init (KwebMseSrcPadClass * klass)
{
  GObjectClass *oclass = G_OBJECT_CLASS (klass);
  oclass->finalize = GST_DEBUG_FUNCPTR (kweb_mse_src_pad_finalize);
}

// TODO: Check if this struct is even necessary.
// The custom pad should be able to keep track of information for each track.
typedef struct
{
  KwebMediaSourceTrack *track;
  GstPad *pad;
  GstStream *info;
} Stream;

/**
 * KwebMseSrc:
 *
 * Since: 1.24
 */
struct _KwebMseSrc
{
  GstElement base;

  KwebMediaSource *media_source;
  GMutex media_source_lock;

  guint group_id;
  GstStreamCollection *collection;
  GHashTable *streams;
  GMutex streams_lock;
  /* kweb: the element has gone from paused to ready, or is on its way: no stream is made
   * known until it starts again. An append does that on a thread of its own, while the
   * player that is let go of stops the element, and urisourcebin takes for granted that a
   * source it has stopped adds no pad: it asserts so, which ended the page's process.
   * With the streams' lock. */
  gboolean stopped;

  GstClockTime duration;
  GstClockTime start_time;
  gdouble rate;
  KwebMseSrcReadyState ready_state;

  ReadyStateUpdateTask *ready_state_update_task;

  /* kweb: with the media source's lock. Playback stood for want of data, since when it has
   * not had enough again; a seek was made, and playback has not gone on since. */
  gboolean ran_dry;
  gboolean sought;

  /* kweb: the element was attached to a media source that has its streams already
   * (kweb_mse_src_attach_at): they are made known once the element runs. */
  gboolean resumes;

  /* kweb: how often the streams were sent elsewhere (kweb_mse_src_start_at): once when that
   * begins and once when it is done, so odd in between. */
  gint sendings;

  GstFlowCombiner *flow_combiner;
  GMutex flow_combiner_lock;

  gchar *uri;
};

static void kweb_mse_src_uri_handler_init (gpointer g_iface,
    gpointer iface_data);
static GstStateChangeReturn kweb_mse_src_change_state (GstElement * element,
    GstStateChange transition);
static gboolean kweb_mse_src_send_event (GstElement * element, GstEvent * event);
static void update_ready_state_for_init_segment (KwebMseSrc * self);
static void update_ready_state (KwebMseSrc * self);

G_DEFINE_TYPE_WITH_CODE (KwebMseSrc, kweb_mse_src, GST_TYPE_ELEMENT,
    G_IMPLEMENT_INTERFACE (GST_TYPE_URI_HANDLER, kweb_mse_src_uri_handler_init));

static void
kweb_mse_src_constructed (GObject * object)
{
  KwebMseSrc *self = KWEB_MSE_SRC (object);

  G_OBJECT_CLASS (kweb_mse_src_parent_class)->constructed (object);
  GST_OBJECT_FLAG_SET (self, GST_ELEMENT_FLAG_SOURCE);
}

static void
kweb_mse_src_dispose (GObject * object)
{
  KwebMseSrc *self = KWEB_MSE_SRC (object);
  g_clear_pointer (&self->ready_state_update_task,
      ready_state_update_task_free);
  gst_clear_object (&self->media_source);
  g_mutex_clear (&self->media_source_lock);
  gst_clear_object (&self->collection);
  g_clear_pointer (&self->streams, g_hash_table_unref);
  g_mutex_clear (&self->streams_lock);
  g_clear_pointer (&self->flow_combiner, gst_flow_combiner_free);
  g_mutex_clear (&self->flow_combiner_lock);
  G_OBJECT_CLASS (kweb_mse_src_parent_class)->dispose (object);
}

static void
kweb_mse_src_finalize (GObject * object)
{
  KwebMseSrc *self = KWEB_MSE_SRC (object);

  g_clear_pointer (&self->uri, g_free);

  G_OBJECT_CLASS (kweb_mse_src_parent_class)->finalize (object);
}

static void
kweb_mse_src_get_property (GObject * object, guint prop_id, GValue * value,
    GParamSpec * pspec)
{
  KwebMseSrc *self = KWEB_MSE_SRC (object);

  switch (prop_id) {
    case PROP_DURATION:
      g_value_set_uint64 (value, kweb_mse_src_get_duration (self));
      break;
    case PROP_POSITION:
      g_value_set_uint64 (value, kweb_mse_src_get_position (self));
      break;
    case PROP_READY_STATE:
      g_value_set_enum (value, kweb_mse_src_get_ready_state (self));
      break;
    case PROP_N_AUDIO:
      g_value_set_uint (value, kweb_mse_src_get_n_audio (self));
      break;
    case PROP_N_TEXT:
      g_value_set_uint (value, kweb_mse_src_get_n_text (self));
      break;
    case PROP_N_VIDEO:
      g_value_set_uint (value, kweb_mse_src_get_n_video (self));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
  }
}

static void
kweb_mse_src_set_property (GObject * object, guint prop_id,
    const GValue * value, GParamSpec * pspec)
{
  KwebMseSrc *self = KWEB_MSE_SRC (object);

  switch (prop_id) {
    case PROP_DURATION:
      kweb_mse_src_set_duration (self, g_value_get_uint64 (value));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
      break;
  }
}

static void
kweb_mse_src_class_init (KwebMseSrcClass * klass)
{
  GObjectClass *oclass = (GObjectClass *) klass;
  GstElementClass *eclass = (GstElementClass *) klass;

  oclass->constructed = GST_DEBUG_FUNCPTR (kweb_mse_src_constructed);
  oclass->finalize = GST_DEBUG_FUNCPTR (kweb_mse_src_finalize);
  oclass->dispose = GST_DEBUG_FUNCPTR (kweb_mse_src_dispose);
  oclass->get_property = GST_DEBUG_FUNCPTR (kweb_mse_src_get_property);
  oclass->set_property = GST_DEBUG_FUNCPTR (kweb_mse_src_set_property);

  eclass->change_state = GST_DEBUG_FUNCPTR (kweb_mse_src_change_state);
  eclass->send_event = GST_DEBUG_FUNCPTR (kweb_mse_src_send_event);

  /**
   * KwebMseSrc:position:
   *
   * The playback position as a #GstClockTime
   *
   * [Specification](https://html.spec.whatwg.org/multipage/media.html#current-playback-position)
   *
   * Since: 1.24
   */
  properties[PROP_POSITION] = g_param_spec_uint64 ("position",
      "Position",
      "The playback position as a GstClockTime",
      0, G_MAXUINT64, DEFAULT_POSITION, G_PARAM_READABLE |
      G_PARAM_STATIC_STRINGS);

  /**
   * KwebMseSrc:duration:
   *
   * The duration of the stream as a #GstClockTime
   *
   * [Specification](https://html.spec.whatwg.org/multipage/media.html#dom-media-duration)
   *
   * Since: 1.24
   */
  properties[PROP_DURATION] = g_param_spec_uint64 ("duration",
      "Duration",
      "The duration of the stream as a GstClockTime",
      0, G_MAXUINT64, DEFAULT_DURATION, G_PARAM_READWRITE |
      G_PARAM_STATIC_STRINGS);

  /**
   * KwebMseSrc:ready-state:
   *
   * The Ready State of this element, describing to what level it can supply
   * content for the current #KwebMseSrc:position. This is a separate concept
   * from #KwebMediaSource:ready-state: and corresponds to the HTML Media
   * Element's Ready State.
   *
   * [Specification](https://html.spec.whatwg.org/multipage/media.html#ready-states)
   *
   * Since: 1.24
   */
  properties[PROP_READY_STATE] = g_param_spec_enum ("ready-state",
      "Ready State",
      "The Ready State of this Element",
      KWEB_TYPE_MSE_SRC_READY_STATE,
      DEFAULT_READY_STATE, G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  /**
   * KwebMseSrc:n-audio:
   *
   * The number of audio tracks in the Media Source
   *
   * Since: 1.24
   */
  properties[PROP_N_AUDIO] = g_param_spec_uint ("n-audio",
      "Number of Audio Tracks",
      "The number of audio tracks in the Media Source",
      0, G_MAXINT, 0, G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  /**
   * KwebMseSrc:n-text:
   *
   * The number of text tracks in the Media Source
   *
   * Since: 1.24
   */
  properties[PROP_N_TEXT] = g_param_spec_uint ("n-text",
      "Number of Text Tracks",
      "The number of text tracks in the Media Source",
      0, G_MAXINT, 0, G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  /**
   * KwebMseSrc:n-video:
   *
   * The number of video tracks in the Media Source
   *
   * Since: 1.24
   */
  properties[PROP_N_VIDEO] = g_param_spec_uint ("n-video",
      "Number of Video Tracks",
      "The number of video tracks in the Media Source",
      0, G_MAXINT, 0, G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  g_object_class_install_properties (oclass, N_PROPS, properties);

  gst_element_class_set_static_metadata (eclass, "MseSrc",
      "Generic/Source",
      "Implements a GStreamer Source for the gstreamer-mse API", "Collabora");
  gst_element_class_add_static_pad_template (eclass, &kweb_mse_src_template);

  kweb_mse_init_logging ();
}

static void
clear_stream (Stream * stream)
{
  gst_clear_object (&stream->track);
  gst_clear_object (&stream->info);
  g_free (stream);
}

static GHashTable *
streams_init (const KwebMseSrc * self)
{
  return g_hash_table_new_full (g_direct_hash, g_direct_equal,
      NULL, (GDestroyNotify) clear_stream);
}

static GstStreamCollection *
collection_init (const KwebMseSrc * self)
{
  return gst_stream_collection_new (G_OBJECT_TYPE_NAME (self));
}

static ReadyStateUpdateTask *
ready_state_update_task_new (KwebMseSrc * parent)
{
  ReadyStateUpdateTask *task = g_new0 (ReadyStateUpdateTask, 1);
  g_rec_mutex_init (&task->mutex);
  g_weak_ref_init (&task->parent, parent);
  /* kweb: freed with its GstTask (ready_state_update_task_gone). */
  task->task =
      gst_task_new ((GstTaskFunction) ready_state_update_task_func, task,
      (GDestroyNotify) ready_state_update_task_gone);
  gst_task_set_lock (task->task, &task->mutex);
  return task;
}

/* kweb: the element lets go of the task. The task's function holds the element while
 * it looks at its state, so it can be the last to hold it, and this is then called
 * on the task's own thread: which cannot wait for itself, and still has to unlock
 * the lock that was freed here. The task is told to end; what it uses is freed with
 * the GstTask, when no thread is in it any more. */
static void
ready_state_update_task_free (ReadyStateUpdateTask * task)
{
  g_weak_ref_set (&task->parent, NULL);
  gst_task_stop (task->task);
  if (task->task->thread != g_thread_self ()) {
    gst_task_join (task->task);
  }
  /* (The task may be gone with this.) */
  gst_object_unref (task->task);
}

static void
ready_state_update_task_gone (ReadyStateUpdateTask * task)
{
  g_weak_ref_clear (&task->parent);
  g_rec_mutex_clear (&task->mutex);
  g_free (task);
}

static void
ready_state_update_task_start (ReadyStateUpdateTask * task)
{
  KwebMseSrc *parent = g_weak_ref_get (&task->parent);
  if (parent) {
    gchar *name = g_strdup_printf ("%s:ready-state", GST_OBJECT_NAME (parent));
    g_object_set (task->task, "name", name, NULL);
    g_clear_pointer (&name, g_free);
  }
  gst_clear_object (&parent);
  gst_task_start (task->task);
}

static void
ready_state_update_task_stop (ReadyStateUpdateTask * task)
{
  gst_task_stop (task->task);
}

static void
ready_state_update_task_join (ReadyStateUpdateTask * task)
{
  gst_task_join (task->task);
}

static void
ready_state_update_task_func (ReadyStateUpdateTask * task)
{
  KwebMseSrc *self = (KwebMseSrc *) g_weak_ref_get (&task->parent);

  if (self == NULL) {
    GST_ERROR_OBJECT (task->task, "parent object is gone, stopping");
    gst_task_stop (task->task);
    return;
  }

  update_ready_state (self);
  gst_object_unref (self);
  /* kweb: not once a second: that long a page waited to be told it can play. */
  g_usleep (G_TIME_SPAN_SECOND / 10);
}

static void
kweb_mse_src_init (KwebMseSrc * self)
{
  self->group_id = gst_util_group_id_next ();
  self->streams = streams_init (self);
  self->collection = collection_init (self);
  self->uri = NULL;
  self->start_time = 0;
  self->rate = 1;
  self->resumes = FALSE;
  self->media_source = NULL;
  g_mutex_init (&self->media_source_lock);
  g_mutex_init (&self->streams_lock);
  self->flow_combiner = gst_flow_combiner_new ();
  g_mutex_init (&self->flow_combiner_lock);
  self->ready_state_update_task = ready_state_update_task_new (self);
}

/**
 * kweb_mse_src_get_position:
 * @self: #KwebMseSrc instance
 *
 * Gets the current playback position of @self.
 *
 * [Specification](https://html.spec.whatwg.org/multipage/media.html#current-playback-position)
 *
 * Returns: The playback position of this Element as a #GstClockTime
 * Since: 1.24
 */
GstClockTime
kweb_mse_src_get_position (KwebMseSrc * self)
{
  g_return_val_if_fail (KWEB_IS_MSE_SRC (self), GST_CLOCK_TIME_NONE);
  gint64 position;
  gboolean success = gst_element_query_position (GST_ELEMENT (self),
      GST_FORMAT_TIME, &position);
  if (success)
    return (GstClockTime) position;
  else
    return DEFAULT_POSITION;
}

static void
update_pad_duration (KwebMseSrc * self, KwebMseSrcPad * pad)
{
  pad->segment.duration = self->duration;
  pad->does_need_segment = TRUE;
}

void
kweb_mse_src_set_duration (KwebMseSrc * self, GstClockTime duration)
{
  g_return_if_fail (KWEB_IS_MSE_SRC (self));

  self->duration = duration;

  gst_element_foreach_src_pad (GST_ELEMENT (self),
      (GstElementForeachPadFunc) update_pad_duration, NULL);

  gst_element_post_message (GST_ELEMENT (self),
      gst_message_new_duration_changed (GST_OBJECT (self)));
}

/**
 * kweb_mse_src_get_duration:
 * @self: #KwebMseSrc instance
 *
 * Gets the duration of @self.
 *
 * [Specification](https://html.spec.whatwg.org/multipage/media.html#dom-media-duration)
 *
 * Returns: The duration of this stream as a #GstClockTime
 * Since: 1.24
 */
GstClockTime
kweb_mse_src_get_duration (KwebMseSrc * self)
{
  g_return_val_if_fail (KWEB_IS_MSE_SRC (self), DEFAULT_DURATION);
  return self->duration;
}

/**
 * kweb_mse_src_get_ready_state:
 * @self: #KwebMseSrc instance
 *
 * The Ready State of @self, describing to what level it can supply content for
 * the current #KwebMseSrc:position. This is a separate concept from
 * #KwebMediaSource:ready-state: and corresponds to the HTML Media Element's
 * Ready State.
 *
 * [Specification](https://html.spec.whatwg.org/multipage/media.html#ready-states)
 *
 * Returns: the current #KwebMseSrcReadyState
 * Since: 1.24
 */
KwebMseSrcReadyState
kweb_mse_src_get_ready_state (KwebMseSrc * self)
{
  g_return_val_if_fail (KWEB_IS_MSE_SRC (self), DEFAULT_READY_STATE);
  return self->ready_state;
}

static guint
n_streams_by_type (KwebMseSrc * self, KwebMediaSourceTrackType type)
{
  guint count = 0;
  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->streams);
  for (gpointer key; g_hash_table_iter_next (&iter, &key, NULL);) {
    KwebMediaSourceTrack *track = KWEB_MEDIA_SOURCE_TRACK (key);
    KwebMediaSourceTrackType stream_type =
        kweb_media_source_track_get_track_type (track);
    if (type == stream_type) {
      count++;
    }
  }
  return count;
}

/**
 * kweb_mse_src_get_n_audio:
 * @self: #KwebMseSrc instance
 *
 * Returns: the number of audio tracks available from this source
 * Since: 1.24
 */
guint
kweb_mse_src_get_n_audio (KwebMseSrc * self)
{
  g_return_val_if_fail (KWEB_IS_MSE_SRC (self), 0);
  return n_streams_by_type (self, KWEB_MEDIA_SOURCE_TRACK_TYPE_AUDIO);
}

/**
 * kweb_mse_src_get_n_text:
 * @self: #KwebMseSrc instance
 *
 * Returns: the number of text tracks available from this source
 * Since: 1.24
 */
guint
kweb_mse_src_get_n_text (KwebMseSrc * self)
{
  g_return_val_if_fail (KWEB_IS_MSE_SRC (self), 0);
  return n_streams_by_type (self, KWEB_MEDIA_SOURCE_TRACK_TYPE_TEXT);
}

/**
 * kweb_mse_src_get_n_video:
 * @self: #KwebMseSrc instance
 *
 * Returns: the number of video tracks available from this source
 * Since: 1.24
 */
guint
kweb_mse_src_get_n_video (KwebMseSrc * self)
{
  g_return_val_if_fail (KWEB_IS_MSE_SRC (self), 0);
  return n_streams_by_type (self, KWEB_MEDIA_SOURCE_TRACK_TYPE_VIDEO);
}

void
kweb_mse_src_decode_error (KwebMseSrc * self)
{
  g_return_if_fail (KWEB_IS_MSE_SRC (self));
  KwebMseSrcReadyState ready_state = g_atomic_int_get (&self->ready_state);
  if (ready_state == KWEB_MSE_SRC_READY_STATE_HAVE_NOTHING) {
    GST_ELEMENT_ERROR (self, STREAM, DECODE, (DECODE_ERROR),
        ("the necessary decoder may be missing from this installation"));
  } else {
    GST_ELEMENT_ERROR (self, STREAM, DECODE, (DECODE_ERROR),
        ("the stream may be corrupt"));
  }
}

void
kweb_mse_src_network_error (KwebMseSrc * self)
{
  g_return_if_fail (KWEB_IS_MSE_SRC (self));
  KwebMseSrcReadyState ready_state = g_atomic_int_get (&self->ready_state);
  if (ready_state == KWEB_MSE_SRC_READY_STATE_HAVE_NOTHING) {
    GST_ELEMENT_ERROR (self, RESOURCE, OPEN_READ, (NETWORK_ERROR),
        ("an error occurred before any media was read"));
  } else {
    GST_ELEMENT_ERROR (self, RESOURCE, READ, (NETWORK_ERROR),
        ("an error occurred while reading media"));
  }
}

static inline gboolean
is_streamable (KwebMediaSourceTrack * track)
{
  switch (kweb_media_source_track_get_track_type (track)) {
    case KWEB_MEDIA_SOURCE_TRACK_TYPE_AUDIO:
    case KWEB_MEDIA_SOURCE_TRACK_TYPE_TEXT:
    case KWEB_MEDIA_SOURCE_TRACK_TYPE_VIDEO:
      return TRUE;
    default:
      return FALSE;
  }
}

static GstStream *
create_gst_stream (KwebMediaSourceTrack * track)
{
  gchar *stream_id = g_strdup_printf ("%s-%s",
      GST_OBJECT_NAME (track), kweb_media_source_track_get_id (track));
  GstStream *stream = gst_stream_new (stream_id,
      kweb_media_source_track_get_initial_caps (track),
      kweb_media_source_track_get_stream_type (track), GST_STREAM_FLAG_SELECT);
  g_free (stream_id);
  return stream;
}

static void
set_flushing_and_signal (KwebMseSrcPad * pad)
{
  GST_TRACE_OBJECT (pad, "locking");
  LINKED_OR_FLUSHING_LOCK (pad);
  g_atomic_int_set (&pad->flushing, TRUE);
  LINKED_OR_FLUSHING_SIGNAL (pad);
  LINKED_OR_FLUSHING_UNLOCK (pad);
  GST_TRACE_OBJECT (pad, "done");
}

static void
clear_flushing (KwebMseSrcPad * pad)
{
  GST_TRACE_OBJECT (pad, "locking");
  LINKED_OR_FLUSHING_LOCK (pad);
  g_atomic_int_set (&pad->flushing, FALSE);
  LINKED_OR_FLUSHING_UNLOCK (pad);
  GST_TRACE_OBJECT (pad, "done");
}

/* kweb: the pad's task has something in hand to pass on: if the pad was sent elsewhere
 * (kweb_mse_src_start_at) what comes now is from there, and a segment says so first. */
static void
go_where_sent (KwebMseSrcPad * pad)
{
  LINKED_OR_FLUSHING_LOCK (pad);
  GstClockTime sent_to = pad->sent_to;
  pad->sent_to = GST_CLOCK_TIME_NONE;
  LINKED_OR_FLUSHING_UNLOCK (pad);
  if (!GST_CLOCK_TIME_IS_VALID (sent_to)) {
    return;
  }
  GstSegment *segment = &(pad->segment);
  segment->base = 0;
  segment->start = sent_to;
  segment->position = sent_to;
  segment->time = sent_to;
  g_atomic_int_set (&pad->does_need_segment, TRUE);
}

static void
flush_stream (KwebMseSrc * self, Stream * stream, gboolean is_seek)
{
  KwebMseSrcPad *pad = KWEB_MSE_SRC_PAD (stream->pad);
  gst_pad_push_event (GST_PAD (pad), gst_event_new_flush_start ());

  if (is_seek) {
    GST_DEBUG_OBJECT (pad, "flushing for seek to %" GST_TIMEP_FORMAT,
        &self->start_time);
    set_flushing_and_signal (pad);
    /* kweb: (held: see there) */
    kweb_media_source_track_hold (stream->track);
    gst_pad_stop_task (GST_PAD (pad));
    kweb_media_source_track_release (stream->track);
    GST_DEBUG_OBJECT (pad, "stopped task");
    /* kweb: what was kept to try again is from before the seek. */
    gst_clear_mini_object (&pad->held);
    pad->refusals = 0;
    LINKED_OR_FLUSHING_LOCK (pad);
    pad->sent_to = GST_CLOCK_TIME_NONE;
    LINKED_OR_FLUSHING_UNLOCK (pad);
    GstSegment *segment = &(pad->segment);
    segment->base = 0;
    segment->start = self->start_time;
    segment->position = self->start_time;
    segment->time = self->start_time;
    segment->rate = self->rate;
  } else {
    kweb_media_source_track_flush (stream->track);
  }

  g_atomic_int_set (&pad->does_need_segment, TRUE);

  gst_pad_push_event (GST_PAD (pad), gst_event_new_flush_stop (is_seek));
}

static void
flush_all_streams (KwebMseSrc * self, gboolean is_seek)
{
  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->streams);
  for (gpointer value; g_hash_table_iter_next (&iter, NULL, &value);) {
    flush_stream (self, (Stream *) value, is_seek);
  }
}

static void
resume_all_streams (KwebMseSrc * self)
{
  GstState state;
  gst_element_get_state (GST_ELEMENT (self), &state, NULL, 0);
  gboolean active = state > GST_STATE_READY;

  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->streams);
  for (gpointer value; g_hash_table_iter_next (&iter, NULL, &value);) {
    Stream *stream = value;
    GstPad *pad = GST_PAD (stream->pad);
    if (active) {
      clear_flushing (KWEB_MSE_SRC_PAD (pad));
      gst_pad_start_task (pad, (GstTaskFunction) pad_task, pad, NULL);
    }
  }
}

static void
tear_down_stream (KwebMseSrc * self, Stream * stream)
{
  GST_DEBUG_OBJECT (self, "tearing down stream %s",
      kweb_media_source_track_get_id (stream->track));

  flush_stream (self, stream, FALSE);
  gst_pad_set_active (stream->pad, FALSE);

  if (gst_stream_collection_get_size (self->collection) > 0) {
    gst_element_remove_pad (GST_ELEMENT (self), stream->pad);
    FLOW_COMBINER_LOCK (self);
    gst_flow_combiner_remove_pad (self->flow_combiner, stream->pad);
    FLOW_COMBINER_UNLOCK (self);
  }
}


static void
tear_down_all_streams (KwebMseSrc * self)
{
  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->streams);
  for (gpointer value; g_hash_table_iter_next (&iter, NULL, &value);) {
    tear_down_stream (self, (Stream *) value);
    g_hash_table_iter_remove (&iter);
  }
}

/* kweb: an element attached to a media source that has its streams already
 * (kweb_mse_src_attach_at) makes them known itself, once it runs: nothing will be
 * appended to tell of them. From a thread of its own, as an append's is when it
 * tells of them: the pads' way through the player is not for the thread that
 * changes states. The source buffers are first told where to feed from: what they
 * had fed to the element before is gone with it. */
static void
resume_streams (GstElement * element, G_GNUC_UNUSED gpointer user_data)
{
  KwebMseSrc *self = KWEB_MSE_SRC (element);

  GstState state = GST_STATE_NULL;
  gst_element_get_state (element, &state, NULL, 2 * GST_SECOND);
  if (state <= GST_STATE_READY) {
    GST_DEBUG_OBJECT (self, "not running, the streams are not made known");
    return;
  }

  MEDIA_SOURCE_LOCK (self);
  KwebMediaSource *media_source =
      self->media_source ? gst_object_ref (self->media_source) : NULL;
  MEDIA_SOURCE_UNLOCK (self);
  if (media_source == NULL) {
    return;
  }

  GST_OBJECT_LOCK (self);
  GstClockTime start_time = self->start_time;
  GST_OBJECT_UNLOCK (self);

  GST_DEBUG_OBJECT (self, "resuming at %" GST_TIMEP_FORMAT, &start_time);
  STREAMS_LOCK (self);
  kweb_media_source_seek (media_source, start_time);
  STREAMS_UNLOCK (self);
  kweb_mse_src_emit_streams (self, NULL, 0);
  gst_object_unref (media_source);
}

static GstStateChangeReturn
kweb_mse_src_change_state (GstElement * element, GstStateChange transition)
{
  KwebMseSrc *self = KWEB_MSE_SRC (element);
  switch (transition) {
    case GST_STATE_CHANGE_PAUSED_TO_READY:
      ready_state_update_task_stop (self->ready_state_update_task);
      /* kweb: under the streams' lock, and none come after (see `stopped`). */
      STREAMS_LOCK (self);
      self->stopped = TRUE;
      tear_down_all_streams (self);
      STREAMS_UNLOCK (self);
      break;
    case GST_STATE_CHANGE_READY_TO_NULL:
      ready_state_update_task_join (self->ready_state_update_task);
      kweb_mse_src_detach (self);
      break;
    case GST_STATE_CHANGE_READY_TO_PAUSED:
      STREAMS_LOCK (self);
      self->stopped = FALSE;
      STREAMS_UNLOCK (self);
      ready_state_update_task_start (self->ready_state_update_task);
      break;
    default:
      break;
  }
  GstStateChangeReturn result =
      GST_ELEMENT_CLASS (kweb_mse_src_parent_class)->change_state (element,
      transition);
  if (transition == GST_STATE_CHANGE_READY_TO_PAUSED &&
      result != GST_STATE_CHANGE_FAILURE && g_atomic_int_get (&self->resumes)) {
    gst_element_call_async (element, resume_streams, NULL, NULL);
  }
  return result;
}

static void
kweb_mse_src_seek (KwebMseSrc * self, GstClockTime start_time, gdouble rate)
{
  GST_OBJECT_LOCK (self);
  self->start_time = start_time;
  self->rate = rate;
  GST_OBJECT_UNLOCK (self);

  /* kweb: a seek and the streams being made known (kweb_mse_src_emit_streams, on
   * another thread) must not run into one another, so the seek holds the lock of
   * the streams from its first step to its last. It did not: a seek that found no
   * streams yet stopped no pad's task, the streams could then come with their tasks
   * running, the seek went on to empty the tracks under them, and the tasks took
   * that for a flush of their own. (It also went through the table of streams while
   * the other thread wrote to it.) */
  STREAMS_LOCK (self);
  MEDIA_SOURCE_LOCK (self);
  self->sought = TRUE;
  self->ran_dry = FALSE;
  flush_all_streams (self, TRUE);
  if (self->media_source) {
    GST_DEBUG_OBJECT (self, "seeking on media source %" GST_PTR_FORMAT,
        self->media_source);
    kweb_media_source_seek (self->media_source, start_time);
  } else {
    GST_DEBUG_OBJECT (self, "detached, not seeking on media source");
  }
  MEDIA_SOURCE_UNLOCK (self);
  resume_all_streams (self);
  STREAMS_UNLOCK (self);
}

/* kweb: where a pipeline that has no first picture yet is to begin. A page may jump as soon
 * as it knows what the media is, before there is any, and then append only what is around
 * there. A seek of the pipeline waits for its first picture, which is made from what is at
 * its start: from the beginning, and that may never come.
 *
 * The pipeline is only being built then, and must not be flushed: playbin blocks the pads
 * of the streams until it has them all, a flush waits for the tasks behind those pads, and
 * two jumps in a row stopped the page for ever. So nothing is waited for. The tracks go to
 * the other place, and each pad's task says so with a new segment before it hands on the
 * first frame from there. What went on before is not taken back; the seek that the player
 * makes once there is a picture sees to that. */
void
kweb_mse_src_start_at (KwebMseSrc * self, GstClockTime position)
{
  g_return_if_fail (KWEB_IS_MSE_SRC (self));
  g_return_if_fail (GST_CLOCK_TIME_IS_VALID (position));

  STREAMS_LOCK (self);
  GST_OBJECT_LOCK (self);
  gboolean is_there = self->start_time == position;
  self->start_time = position;
  GST_OBJECT_UNLOCK (self);
  if (is_there) {
    /* (Or the player's seek was faster.) */
    STREAMS_UNLOCK (self);
    return;
  }

  MEDIA_SOURCE_LOCK (self);
  self->sought = TRUE;
  self->ran_dry = FALSE;
  g_atomic_int_inc (&self->sendings);
  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->streams);
  for (gpointer value; g_hash_table_iter_next (&iter, NULL, &value);) {
    KwebMseSrcPad *pad = KWEB_MSE_SRC_PAD (((Stream *) value)->pad);
    LINKED_OR_FLUSHING_LOCK (pad);
    pad->sent_to = position;
    LINKED_OR_FLUSHING_UNLOCK (pad);
  }
  if (self->media_source) {
    kweb_media_source_seek (self->media_source, position);
  }
  g_atomic_int_inc (&self->sendings);
  MEDIA_SOURCE_UNLOCK (self);
  resume_all_streams (self);
  STREAMS_UNLOCK (self);
}

static gboolean
kweb_mse_src_send_event (GstElement * element, GstEvent * event)
{
  if (GST_EVENT_TYPE (event) != GST_EVENT_SEEK) {
    return GST_ELEMENT_CLASS (kweb_mse_src_parent_class)->send_event (element,
        event);
  }

  KwebMseSrc *self = KWEB_MSE_SRC (element);

  gdouble rate;
  GstFormat format;
  GstSeekType seek_type;
  gint64 start;
  gst_event_parse_seek (event, &rate, &format, NULL, &seek_type, &start, NULL,
      NULL);

  gst_event_unref (event);

  if (format != GST_FORMAT_TIME || seek_type != GST_SEEK_TYPE_SET || rate < 0) {
    GST_ERROR_OBJECT (self,
        "Rejecting unsupported seek event: %" GST_PTR_FORMAT, event);
    return FALSE;
  }

  GST_DEBUG_OBJECT (self, "handling %" GST_PTR_FORMAT, event);
  kweb_mse_src_seek (self, start, rate);
  return TRUE;
}

static inline gboolean
is_flushing (KwebMseSrcPad * pad)
{
  return g_atomic_int_get (&pad->flushing) || GST_PAD_IS_FLUSHING (pad);
}

static gboolean
await_pad_linked_or_flushing (KwebMseSrcPad * pad)
{
  GST_TRACE_OBJECT (pad, "waiting for link");
  LINKED_OR_FLUSHING_LOCK (pad);
  gboolean flushing = FALSE;
  while (!gst_pad_is_linked (GST_PAD_CAST (pad)) && !is_flushing (pad)) {
    LINKED_OR_FLUSHING_WAIT (pad);
  }
  flushing = is_flushing (pad);
  LINKED_OR_FLUSHING_UNLOCK (pad);
  GST_TRACE_OBJECT (pad, "linked");
  return flushing;
}

/* kweb: how often a pad's task tries again what downstream did not take, a hundredth
 * of a second apart, before it gives up as it used to at the first refusal. */
#define PAD_TASK_RETRIES 1000

static void
pad_task (KwebMseSrcPad * pad)
{
  KwebMseSrc *self = NULL;
  GstMiniObject *object = NULL;
  gboolean flushing = await_pad_linked_or_flushing (pad);
  if (flushing) {
    GST_TRACE_OBJECT (pad, "pad is flushing");
    goto pause;
  }

  self = KWEB_MSE_SRC (gst_pad_get_parent_element (GST_PAD (pad)));

  KwebMediaSourceTrack *track = pad->track;

  /* kweb: what the last round could not hand on comes first. */
  gint sendings = g_atomic_int_get (&self->sendings);
  object = g_steal_pointer (&pad->held);
  if (object == NULL) {
    object = kweb_media_source_track_pop (track);
  }

  /* kweb: the track was emptied because it goes elsewhere: on with what comes from there. */
  if (object == NULL && !g_atomic_int_get (&pad->flushing) &&
      (sendings % 2 != 0 || sendings != g_atomic_int_get (&self->sendings))) {
    gst_clear_object (&self);
    g_usleep (G_USEC_PER_SEC / 1000);
    return;
  }

  if (object == NULL) {
    GST_DEBUG_OBJECT (pad, "nothing was popped from track, must be flushing");
    kweb_media_source_track_flush (track);
    goto pause;
  }

  go_where_sent (pad);

  if (!g_atomic_int_get (&pad->sent_stream_start)) {
    const gchar *track_id = kweb_media_source_track_get_id (track);
    GstEvent *event = gst_event_new_stream_start (track_id);
    gst_event_set_group_id (event, self->group_id);
    gst_event_set_stream (event, pad->stream);
    if (!gst_pad_push_event (GST_PAD (pad), event)) {
      GST_DEBUG_OBJECT (pad, "failed to push stream start");
      goto refused;
    }
    GST_TRACE_OBJECT (pad, "stream start");
    g_atomic_int_set (&pad->sent_stream_start, TRUE);
  }

  GstCaps *caps = kweb_media_source_track_get_initial_caps (track);
  if (!g_atomic_int_get (&pad->sent_initial_caps) && GST_IS_CAPS (caps)) {
    GST_DEBUG_OBJECT (pad, "sending initial caps");
    gst_caps_replace (&pad->most_recent_caps, caps);
    GstEvent *event = gst_event_new_caps (caps);
    if (!gst_pad_push_event (GST_PAD (pad), event)) {
      GST_DEBUG_OBJECT (pad, "failed to push caps update");
      goto refused;
    }
    GST_TRACE_OBJECT (pad, "initial caps %" GST_PTR_FORMAT, caps);
    g_atomic_int_set (&pad->sent_initial_caps, TRUE);
  }

  if (g_atomic_int_get (&pad->does_need_segment)) {
    GST_DEBUG_OBJECT (pad, "sending new segment starting@%" GST_TIMEP_FORMAT,
        &pad->segment.time);
    GstEvent *event = gst_event_new_segment (&pad->segment);
    if (!gst_pad_push_event (GST_PAD (pad), event)) {
      GST_DEBUG_OBJECT (pad, "failed to push new segment");
      goto refused;
    }
    GST_TRACE_OBJECT (pad, "segment");
    g_atomic_int_set (&pad->does_need_segment, FALSE);
  }

  if (!g_atomic_int_get (&pad->sent_stream_collection)) {
    GstEvent *event = gst_event_new_stream_collection (self->collection);
    if (!gst_pad_push_event (GST_PAD (pad), event)) {
      GST_DEBUG_OBJECT (pad, "failed to push stream collection");
      goto refused;
    }
    GST_TRACE_OBJECT (pad, "stream collection");
    g_atomic_int_set (&pad->sent_stream_collection, TRUE);
  }

  if (GST_IS_SAMPLE (object)) {
    GstSample *sample = GST_SAMPLE (object);
    GstCaps *sample_caps = gst_sample_get_caps (sample);

    if (!gst_caps_is_equal (pad->most_recent_caps, sample_caps)) {
      GstEvent *event = gst_event_new_caps (sample_caps);
      if (!gst_pad_push_event (GST_PAD (pad), event)) {
        GST_DEBUG_OBJECT (pad, "failed to push new caps");
        goto refused;
      }
      gst_caps_replace (&pad->most_recent_caps, sample_caps);
      GST_TRACE_OBJECT (pad, "new caps %" GST_PTR_FORMAT, sample_caps);
    }

    GstBuffer *buffer = gst_buffer_copy (gst_sample_get_buffer (sample));
    GstClockTime buffer_end = GST_CLOCK_TIME_NONE;
    if (GST_BUFFER_DTS_IS_VALID (buffer)) {
      GstClockTime duration =
          GST_BUFFER_DURATION_IS_VALID (buffer) ? GST_BUFFER_DURATION (buffer) :
          1;
      buffer_end = GST_BUFFER_DTS (buffer) + duration;
    }

    GstFlowReturn push_result = gst_pad_push (GST_PAD (pad), buffer);

    FLOW_COMBINER_LOCK (self);
    GstFlowReturn combined_result =
        gst_flow_combiner_update_pad_flow (self->flow_combiner,
        GST_PAD_CAST (pad), push_result);
    FLOW_COMBINER_UNLOCK (self);

    switch (combined_result) {
      case GST_FLOW_OK:
        if (GST_CLOCK_TIME_IS_VALID (buffer_end)) {
          pad->segment.position = MAX (pad->segment.position, buffer_end);
        }
        break;
      case GST_FLOW_FLUSHING:
        goto refused;
      default:
        GST_ELEMENT_ERROR (self, CORE, PAD, ("failed to push data downstream"),
            ("pad result: %s, combined result %s",
                gst_flow_get_name (push_result),
                gst_flow_get_name (combined_result)));
        goto pause;
    }
  } else if (GST_IS_EVENT (object)) {
    if (GST_EVENT_TYPE (object) == GST_EVENT_EOS) {
      GST_LOG_OBJECT (self, "EOS");
    }
    if (!gst_pad_push_event (GST_PAD (pad),
            gst_event_ref (GST_EVENT (object)))) {
      GST_DEBUG_OBJECT (self, "failed to push enqueued event");
      goto refused;
    }
  } else {
    GST_ERROR_OBJECT (self, "unexpected object on track queue"
        ", only samples and events are supported");
    g_assert_not_reached ();
  }

  /* kweb: the sample or event is this task's own once it is popped, and was never
   * given up: every frame that was played stayed in memory. */
  gst_clear_mini_object (&object);
  pad->refusals = 0;
  gst_clear_object (&self);
  return;

refused:
  /* kweb: downstream did not take an event or a buffer. That ended the task for good
   * (it was paused, and only a seek starts it again), but it is what happens when the
   * element downstream is not running yet: this task goes on the moment its pad is
   * linked, and the player links a pad before it starts what it linked it to. When
   * the first frames were already waiting, the task pushed at once, was refused, and
   * the video never started (a start in ten or twenty, under load). So unless it is
   * this element that is flushing, for a seek or to shut down, what was refused is
   * kept and tried again shortly. */
  if (!g_atomic_int_get (&pad->flushing) && pad->refusals < PAD_TASK_RETRIES) {
    pad->refusals++;
    pad->held = g_steal_pointer (&object);
    gst_clear_object (&self);
    g_usleep (G_USEC_PER_SEC / 100);
    return;
  }
  GST_DEBUG_OBJECT (pad, "giving up what downstream refused");

pause:
  gst_clear_mini_object (&object);
  if (!g_atomic_int_get (&pad->flushing)) {
    gst_pad_pause_task (GST_PAD (pad));
  }
  gst_clear_object (&self);
}

static gboolean
pad_activate_mode (KwebMseSrcPad * pad, GstObject * parent, GstPadMode mode,
    gboolean active)
{
  if (mode != GST_PAD_MODE_PUSH) {
    GST_ERROR_OBJECT (parent, "msesrc only supports push mode");
    return FALSE;
  }

  if (active) {
    gst_pad_start_task (GST_PAD (pad), (GstTaskFunction) pad_task, pad, NULL);
  } else {
    set_flushing_and_signal (pad);
    /* kweb: (held: see there) */
    kweb_media_source_track_hold (pad->track);
    gst_pad_stop_task (GST_PAD (pad));
    kweb_media_source_track_release (pad->track);
    gst_clear_mini_object (&pad->held);
    pad->refusals = 0;
    clear_flushing (pad);
  }

  return TRUE;
}

static GstPadLinkReturn
pad_linked (KwebMseSrcPad * pad, KwebMseSrc * parent, GstPad * sink)
{
  GST_DEBUG_OBJECT (pad, "pad is linked to %" GST_PTR_FORMAT ", resuming task",
      sink);
  LINKED_OR_FLUSHING_LOCK (pad);
  LINKED_OR_FLUSHING_SIGNAL (pad);
  LINKED_OR_FLUSHING_UNLOCK (pad);
  return GST_PAD_LINK_OK;
}

static gboolean
pad_event (KwebMseSrcPad * pad, KwebMseSrc * parent, GstEvent * event)
{
  switch (GST_EVENT_TYPE (event)) {
    case GST_EVENT_SEEK:
      return gst_element_send_event (GST_ELEMENT (parent), event);
    default:
      return gst_pad_event_default (GST_PAD (pad), GST_OBJECT (parent), event);
  }
}

static gboolean
pad_query (KwebMseSrcPad * pad, GstObject * parent, GstQuery * query)
{
  KwebMseSrc *self = KWEB_MSE_SRC (parent);
  switch (GST_QUERY_TYPE (query)) {
    case GST_QUERY_POSITION:{
      /* kweb: or where the pad was sent, which its task has yet to see. */
      LINKED_OR_FLUSHING_LOCK (pad);
      GstClockTime position = GST_CLOCK_TIME_IS_VALID (pad->sent_to) ?
          pad->sent_to : pad->segment.position;
      LINKED_OR_FLUSHING_UNLOCK (pad);
      GstFormat fmt;
      gst_query_parse_position (query, &fmt, NULL);
      if (fmt == GST_FORMAT_TIME && GST_CLOCK_TIME_IS_VALID (position)) {
        GST_TRACE_OBJECT (pad, "position query returning %" GST_TIMEP_FORMAT,
            &position);
        gst_query_set_position (query, GST_FORMAT_TIME, position);
        return TRUE;
      }
      break;
    }
    case GST_QUERY_DURATION:{
      GstFormat fmt;
      gst_query_parse_duration (query, &fmt, NULL);
      if (fmt == GST_FORMAT_TIME) {
        gst_query_set_duration (query, GST_FORMAT_TIME, self->duration);
        return TRUE;
      } else {
        return FALSE;
      }
    }
    case GST_QUERY_SEEKING:{
      GstFormat fmt;
      gst_query_parse_seeking (query, &fmt, NULL, NULL, NULL);
      if (fmt != GST_FORMAT_TIME) {
        return FALSE;
      }
      gst_query_set_seeking (query, GST_FORMAT_TIME, TRUE, 0, self->duration);
      return TRUE;
    }
    default:
      break;
  }
  return gst_pad_query_default (GST_PAD (pad), parent, query);
}

static void
append_stream (KwebMseSrc * self, KwebMediaSourceTrack * track)
{
  if (g_hash_table_contains (self->streams, track)) {
    GST_DEBUG_OBJECT (self, "skipping processed %" GST_PTR_FORMAT, track);
    return;
  }
  GST_DEBUG_OBJECT (self, "creating stream for %" GST_PTR_FORMAT, track);
  guint pad_index = g_hash_table_size (self->streams);
  GstStream *info = create_gst_stream (track);
  Stream stream = {
    .info = gst_object_ref (info),
    .track = gst_object_ref (track),
    .pad = kweb_mse_src_pad_new (track, info, pad_index,
        self->start_time, self->rate),
  };
  g_hash_table_insert (self->streams, track,
      g_memdup2 (&stream, sizeof (Stream)));
  gst_stream_collection_add_stream (self->collection, stream.info);
}

void
kweb_mse_src_emit_streams (KwebMseSrc * self, KwebMediaSourceTrack ** tracks,
    gsize n_tracks)
{
  g_return_if_fail (KWEB_IS_MSE_SRC (self));

  GstElement *element = GST_ELEMENT (self);
  GstObject *object = GST_OBJECT (self);

  update_ready_state_for_init_segment (self);

  /* kweb: the streams are made known together, once every source buffer has said
   * what is in it. They were made known one by one as that came in: the player
   * chose among the streams it knew of, was told of more a moment later, and now and
   * then went on without the picture.
   *
   * The tracks are asked for here, in the same pass that finds every source buffer
   * ready, and not taken from the caller: the caller asked before this was known.
   * With sound and picture ready at the same moment on two threads, the first had
   * the tracks of its own buffer only, found the other ready a moment later, and
   * made its one stream known alone after all; the player then waited for ever. */
  GPtrArray *all_tracks = g_ptr_array_new ();
  MEDIA_SOURCE_LOCK (self);
  gboolean all_known = TRUE;
  gboolean has_source = self->media_source != NULL;
  if (has_source) {
    KwebSourceBufferList *buffers =
        kweb_media_source_get_source_buffers (self->media_source);
    for (guint i = 0; all_known; i++) {
      KwebSourceBuffer *buf = kweb_source_buffer_list_index (buffers, i);
      if (buf == NULL) {
        break;
      }
      all_known = kweb_source_buffer_has_init_segment (buf);
      if (all_known) {
        GPtrArray *of_buffer = kweb_source_buffer_get_all_tracks (buf);
        g_ptr_array_extend (all_tracks, of_buffer, NULL, NULL);
        g_ptr_array_unref (of_buffer);
      }
      kweb_mse_let_go (buf);
    }
    gst_object_unref (buffers);
  }
  MEDIA_SOURCE_UNLOCK (self);
  if (!all_known) {
    GST_DEBUG_OBJECT (self, "waiting for the other source buffers");
    g_ptr_array_unref (all_tracks);
    return;
  }
  if (has_source) {
    tracks = (KwebMediaSourceTrack **) all_tracks->pdata;
    n_tracks = all_tracks->len;
  }

  STREAMS_LOCK (self);
  if (self->stopped) {
    GST_DEBUG_OBJECT (self, "stopped, no streams are made known");
    STREAMS_UNLOCK (self);
    g_ptr_array_unref (all_tracks);
    return;
  }
  gboolean added = FALSE;

  for (gsize i = 0; i < n_tracks; i++) {
    KwebMediaSourceTrack *track = tracks[i];
    if (!is_streamable (track)) {
      continue;
    }
    append_stream (self, track);
  }

  GstState state;
  gst_element_get_state (element, &state, NULL, 0);
  gboolean active = state > GST_STATE_READY;

  GHashTableIter iter;
  g_hash_table_iter_init (&iter, self->streams);
  for (gpointer value; g_hash_table_iter_next (&iter, NULL, &value);) {
    Stream *stream = value;
    GstPad *pad = stream->pad;
    if (active) {
      gst_pad_set_active (pad, TRUE);
    }
    GstElement *parent = gst_pad_get_parent_element (pad);
    if (parent) {
      GST_DEBUG_OBJECT (self, "skipping parented pad %" GST_PTR_FORMAT, pad);
      gst_object_unref (parent);
      continue;
    }
    gst_element_add_pad (element, pad);
    FLOW_COMBINER_LOCK (self);
    gst_flow_combiner_add_pad (self->flow_combiner, pad);
    FLOW_COMBINER_UNLOCK (self);
    added = TRUE;
  }
  STREAMS_UNLOCK (self);

  g_ptr_array_unref (all_tracks);

  /* kweb: only when a stream came. This is called for every initialization segment,
   * also for one that brings nothing new (a change of quality, and the append
   * pipeline reports one segment twice now and then, from two of its threads), and
   * told the player "these are all the streams" each time. */
  if (!added) {
    GST_DEBUG_OBJECT (self, "no new streams");
    return;
  }

  gst_element_no_more_pads (element);
  gst_element_post_message (element, gst_message_new_stream_collection (object,
          self->collection));
}

static GstURIType
kweb_mse_src_uri_get_type (GType type)
{
  return GST_URI_SRC;
}

static const gchar *const *
kweb_mse_src_uri_get_protocols (GType type)
{
  /* kweb: not "mse", which a system's own copy of this element answers to. */
  static const gchar *protocols[] = { "kwebmse", NULL };
  return protocols;
}

static gchar *
kweb_mse_src_uri_get_uri (GstURIHandler * handler)
{
  KwebMseSrc *self = KWEB_MSE_SRC (handler);
  GST_OBJECT_LOCK (self);
  gchar *uri = g_strdup (self->uri);
  GST_OBJECT_UNLOCK (self);
  return uri;
}

static gboolean
kweb_mse_src_uri_set_uri (GstURIHandler * handler, const gchar * uri,
    GError ** error)
{
  KwebMseSrc *self = KWEB_MSE_SRC (handler);
  GST_OBJECT_LOCK (self);
  g_free (self->uri);
  self->uri = g_strdup (uri);
  GST_OBJECT_UNLOCK (self);
  return TRUE;
}

static void
kweb_mse_src_uri_handler_init (gpointer g_iface, gpointer iface_data)
{
  GstURIHandlerInterface *iface = (GstURIHandlerInterface *) g_iface;
  iface->get_type = kweb_mse_src_uri_get_type;
  iface->get_protocols = kweb_mse_src_uri_get_protocols;
  iface->get_uri = kweb_mse_src_uri_get_uri;
  iface->set_uri = kweb_mse_src_uri_set_uri;
}

void
kweb_mse_src_attach (KwebMseSrc * self, KwebMediaSource * media_source)
{
  g_return_if_fail (KWEB_IS_MSE_SRC (self));
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE (media_source));

  MEDIA_SOURCE_LOCK (self);
  g_set_object (&self->media_source, media_source);
  MEDIA_SOURCE_UNLOCK (self);
}

/* kweb: for an element that takes the place of one that was let go while its media
 * source stayed (kweb_media_source_attach_again): playback goes on at `position`, and
 * the streams the media source has are made known once the element runs. */
void
kweb_mse_src_attach_at (KwebMseSrc * self, KwebMediaSource * media_source,
    GstClockTime position)
{
  g_return_if_fail (KWEB_IS_MSE_SRC (self));
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE (media_source));

  GST_OBJECT_LOCK (self);
  self->start_time = GST_CLOCK_TIME_IS_VALID (position) ? position : 0;
  GST_OBJECT_UNLOCK (self);
  g_atomic_int_set (&self->resumes, TRUE);

  kweb_mse_src_attach (self, media_source);
}

void
kweb_mse_src_detach (KwebMseSrc * self)
{
  g_return_if_fail (KWEB_IS_MSE_SRC (self));

  MEDIA_SOURCE_LOCK (self);
  gst_clear_object (&self->media_source);
  MEDIA_SOURCE_UNLOCK (self);
}

static void
set_ready_state (KwebMseSrc * self, KwebMseSrcReadyState ready_state)
{
  if (ready_state == self->ready_state) {
    return;
  }
  GST_DEBUG_OBJECT (self, "ready state %s=>%s",
      mse_src_ready_state_name (self->ready_state),
      mse_src_ready_state_name (ready_state));
  self->ready_state = ready_state;
  g_object_notify_by_pspec (G_OBJECT (self), properties[PROP_READY_STATE]);
}

static void
update_ready_state_for_init_segment (KwebMseSrc * self)
{
  MEDIA_SOURCE_LOCK (self);

  if (self->media_source == NULL) {
    goto done;
  }
  if (self->ready_state != KWEB_MSE_SRC_READY_STATE_HAVE_NOTHING) {
    goto done;
  }
  KwebSourceBufferList *buffers = kweb_media_source_get_source_buffers
      (self->media_source);
  gboolean all_received_init_segment = TRUE;
  for (guint i = 0; all_received_init_segment; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (buffers, i);
    if (buf == NULL) {
      break;
    }
    all_received_init_segment &= kweb_source_buffer_has_init_segment (buf);
    kweb_mse_let_go (buf);
  }
  /* kweb: the list was never let go of: every media source's list of source buffers,
   * and the thread of its event queue, stayed to the end of the process (one for
   * every video a page such as YouTube played through a media source). */
  gst_object_unref (buffers);
  if (!all_received_init_segment) {
    /* kweb: this returned with the lock held, so that with a second source buffer
     * whatever took the lock next waited for ever. */
    goto done;
  }
  set_ready_state (self, MAX (self->ready_state,
          KWEB_MSE_SRC_READY_STATE_HAVE_METADATA));

done:
  MEDIA_SOURCE_UNLOCK (self);
}

static gboolean
has_current_data (KwebMseSrc * self, GstClockTime position,
    GstClockTime duration)
{
  if (!GST_CLOCK_TIME_IS_VALID (position)) {
    return FALSE;
  }
  KwebSourceBufferList *active =
      kweb_media_source_get_active_source_buffers (self->media_source);
  gboolean has_data = TRUE;
  for (guint i = 0; has_data; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (active, i);
    if (buf == NULL) {
      if (i == 0) {
        has_data = FALSE;
        GST_DEBUG_OBJECT (self,
            "no active source buffers, nothing is buffered");
      }
      break;
    }
    has_data = kweb_source_buffer_is_buffered (buf, position);
    kweb_mse_let_go (buf);
  }
  g_object_unref (active);
  return has_data;
}

static gboolean
has_future_data (KwebMseSrc * self, GstClockTime position,
    GstClockTime duration, GstClockTime reserve)
{
  /* kweb: a stream without a length (a live one, an MP4 that says none) never had enough
   * to play. No length is the largest time there is, so the lesser of the two is right. */
  if (!GST_CLOCK_TIME_IS_VALID (position)) {
    return FALSE;
  }
  GstClockTime target_position = MIN (position + reserve, duration);
  KwebSourceBufferList *active =
      kweb_media_source_get_active_source_buffers (self->media_source);
  gboolean has_data = TRUE;
  for (guint i = 0; has_data; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (active, i);
    if (buf == NULL) {
      if (i == 0) {
        has_data = FALSE;
        GST_DEBUG_OBJECT (self,
            "no active source buffers, nothing is buffered");
      }
      break;
    }
    has_data = kweb_source_buffer_is_range_buffered (buf, position,
        target_position);
    kweb_mse_let_go (buf);
  }
  g_object_unref (active);
  return has_data;
}

static gboolean
has_enough_data (KwebMseSrc * self, GstClockTime position, GstClockTime duration)
{
  /* kweb: a stream without a length (a live one, an MP4 that says none) never had enough
   * to play. No length is the largest time there is, so the lesser of the two is right. */
  if (!GST_CLOCK_TIME_IS_VALID (position)) {
    return FALSE;
  }
  GstClockTime target_position = MIN (position + THRESHOLD_ENOUGH_DATA,
      duration);
  KwebSourceBufferList *active =
      kweb_media_source_get_active_source_buffers (self->media_source);
  gboolean has_data = TRUE;
  for (guint i = 0; has_data; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (active, i);
    if (buf == NULL) {
      if (i == 0) {
        has_data = FALSE;
        GST_DEBUG_OBJECT (self,
            "no active source buffers, nothing is buffered");
      }
      break;
    }
    has_data = kweb_source_buffer_is_range_buffered (buf, position,
        target_position);
    kweb_mse_let_go (buf);
  }
  g_object_unref (active);
  return has_data;
}

/* kweb: where playback is, by what plays (the sinks of the pipeline this element is
 * in). The element's own position is how far it has handed media on, which is ahead
 * of playback by what the queues after it hold: the ready state went by that, and so
 * said "nothing to play" while the last seconds of a stream were still to be played. */
static GstObject *
top_of_pipeline (KwebMseSrc * self)
{
  GstObject *top = gst_object_ref (GST_OBJECT (self));
  for (;;) {
    GstObject *parent = gst_object_get_parent (top);
    if (parent == NULL) {
      break;
    }
    gst_object_unref (top);
    top = parent;
  }
  return top;
}

/* kweb: how much the decoders keep back: pictures that are not shown in the order they are
 * decoded in, and those several threads work on, come out only when what follows them has
 * gone in. They say so themselves (H.264 0.13 to 0.23 s; VP9 and AV1 nothing). Playback
 * can't go on to the end of what there is, while there may be more, but to that much before
 * it. (Not with the media source's lock held: the question goes through the pipeline.) */
GstClockTime
kweb_mse_src_get_decoder_delay (KwebMseSrc * self)
{
  g_return_val_if_fail (KWEB_IS_MSE_SRC (self), 0);
  GstClockTime delay = 0;
  GstObject *top = top_of_pipeline (self);
  if (GST_IS_BIN (top)) {
    GstIterator *it = gst_bin_iterate_recurse (GST_BIN (top));
    GValue item = G_VALUE_INIT;
    /* (The pipeline changes while it is gone through: what was found will do, it is asked
     * again soon.) */
    while (gst_iterator_next (it, &item) == GST_ITERATOR_OK) {
      GstElement *element = g_value_get_object (&item);
      GstElementFactory *factory = gst_element_get_factory (element);
      GstPad *pad = factory != NULL && gst_element_factory_list_is_type (factory,
          GST_ELEMENT_FACTORY_TYPE_DECODER) ?
          gst_element_get_static_pad (element, "src") : NULL;
      if (pad != NULL) {
        GstQuery *query = gst_query_new_latency ();
        if (gst_pad_query (pad, query)) {
          GstClockTime least;
          gst_query_parse_latency (query, NULL, &least, NULL);
          if (GST_CLOCK_TIME_IS_VALID (least)) {
            delay = MAX (delay, least);
          }
        }
        gst_query_unref (query);
        gst_object_unref (pad);
      }
      g_value_reset (&item);
    }
    g_value_unset (&item);
    gst_iterator_free (it);
  }
  gst_object_unref (top);
  return delay;
}

static GstClockTime
playback_position (KwebMseSrc * self)
{
  GstObject *top = top_of_pipeline (self);
  gint64 position = -1;
  gboolean known = top != GST_OBJECT (self) && GST_IS_ELEMENT (top) &&
      gst_element_query_position (GST_ELEMENT (top), GST_FORMAT_TIME, &position)
      && position >= 0;
  gst_object_unref (top);
  return known ? (GstClockTime) position : kweb_mse_src_get_position (self);
}

/* kweb: a position a little before media counts as the media's start. Within a second of it
 * near the stream's beginning: Chromium's room for seeking to the start
 * (kSeekToStartFudgeRoom). hls.js with an MPEG-TS stream buffers from 0.083 s (its first
 * frame) while the element stands at 0: the ready state stayed "metadata", autoplay never
 * began, and hls.js, which jumps holes only in media that plays, waited for ever (kaa.lt,
 * 2026-12-12). Anywhere else within a quarter of a second, Firefox's room (half its
 * EOS_FUZZ): with pictures that are not shown in the order they are decoded in, the piece
 * "from 5 s" begins at 5.08, and a jump to 5 stood there for ever with all its media in
 * (2026-12-22). Called with the media source lock held. */
#define GAP_AT_THE_START GST_SECOND
#define GAP_ANYWHERE (250 * GST_MSECOND)

static GstClockTime
position_past_gap (KwebMseSrc * self, GstClockTime position)
{
  if (!GST_CLOCK_TIME_IS_VALID (position)) {
    return position;
  }
  GstClockTime most =
      position < GAP_AT_THE_START ? GAP_AT_THE_START : GAP_ANYWHERE;
  KwebSourceBufferList *active =
      kweb_media_source_get_active_source_buffers (self->media_source);
  GstClockTime start = position;
  gboolean all = TRUE;
  guint i = 0;
  for (KwebSourceBuffer * buf; all
      && (buf = kweb_source_buffer_list_index (active, i)) != NULL; i++) {
    GArray *ranges = kweb_source_buffer_get_buffered (buf, NULL);
    /* (The first range that is not over by then: around the position, or after it.) */
    gboolean near = FALSE;
    for (guint r = 0; ranges != NULL && r < ranges->len; r++) {
      KwebMediaSourceRange *range =
          &g_array_index (ranges, KwebMediaSourceRange, r);
      if (range->end <= position) {
        continue;
      }
      if (range->start <= position) {
        near = TRUE;
      } else if (range->start - position <= most) {
        near = TRUE;
        start = MAX (start, range->start);
      }
      break;
    }
    all = near;
    g_clear_pointer (&ranges, g_array_unref);
    kweb_mse_let_go (buf);
  }
  g_object_unref (active);
  return all && i > 0 ? start : position;
}

/* kweb: of a stream that has ended: there is nothing after `position` that is still to come.
 * Sound and picture seldom end together, and where the shorter of them has ended it has all
 * it will have (the standard has its last range go on to the end of the longer one). It had
 * "no data" there, so that the player was stopped to wait for more, and the video never
 * ended: H.264 with AAC that is 45 ms shorter. */
static gboolean
has_all_there_will_be (KwebMseSrc * self, GstClockTime position)
{
  if (!GST_CLOCK_TIME_IS_VALID (position)) {
    return FALSE;
  }
  KwebSourceBufferList *active =
      kweb_media_source_get_active_source_buffers (self->media_source);
  gboolean has_data = TRUE;
  guint i = 0;
  for (KwebSourceBuffer * buf; has_data
      && (buf = kweb_source_buffer_list_index (active, i)) != NULL; i++) {
    GArray *ranges = kweb_source_buffer_get_buffered (buf, NULL);
    has_data = ranges != NULL && ranges->len > 0
        && (g_array_index (ranges, KwebMediaSourceRange,
            ranges->len - 1).end <= position
        || kweb_source_buffer_is_buffered (buf, position));
    g_clear_pointer (&ranges, g_array_unref);
    kweb_mse_let_go (buf);
  }
  g_object_unref (active);
  return has_data && i > 0;
}

static void
update_ready_state (KwebMseSrc * self)
{
  /* (Of no interest while there is plenty.) */
  GstClockTime delay = self->ready_state == KWEB_MSE_SRC_READY_STATE_HAVE_ENOUGH_DATA
      && !self->sought ? 0 : kweb_mse_src_get_decoder_delay (self);

  MEDIA_SOURCE_LOCK (self);

  if (self->media_source == NULL) {
    goto done;
  }

  if (self->ready_state < KWEB_MSE_SRC_READY_STATE_HAVE_METADATA) {
    goto done;
  }

  GstClockTime position = position_past_gap (self, playback_position (self));
  GstClockTime duration = self->duration;

  /* kweb: once the stream has ended, what there is is all there will be. A stream
   * that stops a little short of the length (sound and picture seldom end together)
   * had "not enough" for its last seconds otherwise, and playback waited for more. */
  gboolean ended = kweb_media_source_get_ready_state (self->media_source) ==
      KWEB_MEDIA_SOURCE_READY_STATE_ENDED;

  /* kweb: how much there has to be ahead of the position for playback to go on, or to
   * begin. It was a second always: a live stream with a second in reserve began that much
   * later, stayed that much further behind, and one sent to half a second before its edge
   * stood there. */
  gboolean plays = !self->sought
      && self->ready_state >= KWEB_MSE_SRC_READY_STATE_HAVE_FUTURE_DATA;
  GstClockTime reserve = delay + THRESHOLD_MARGIN;
  if (!plays) {
    reserve = self->ran_dry ? THRESHOLD_FUTURE_DATA :
        reserve + THRESHOLD_TO_BEGIN;
  }
  reserve = MIN (reserve, THRESHOLD_FUTURE_DATA);

  if (has_enough_data (self, position, duration)) {
    set_ready_state (self, KWEB_MSE_SRC_READY_STATE_HAVE_ENOUGH_DATA);
  } else if (ended && has_all_there_will_be (self, position)) {
    set_ready_state (self, KWEB_MSE_SRC_READY_STATE_HAVE_ENOUGH_DATA);
  } else if (has_future_data (self, position, duration, reserve)) {
    set_ready_state (self, KWEB_MSE_SRC_READY_STATE_HAVE_FUTURE_DATA);
  } else if (has_current_data (self, position, duration)) {
    set_ready_state (self, KWEB_MSE_SRC_READY_STATE_HAVE_CURRENT_DATA);
  } else {
    set_ready_state (self, KWEB_MSE_SRC_READY_STATE_HAVE_METADATA);
  }

  if (self->ready_state >= KWEB_MSE_SRC_READY_STATE_HAVE_FUTURE_DATA) {
    self->sought = FALSE;
    if (self->ready_state == KWEB_MSE_SRC_READY_STATE_HAVE_ENOUGH_DATA) {
      self->ran_dry = FALSE;
    }
  } else if (plays) {
    self->ran_dry = TRUE;
  }

done:
  MEDIA_SOURCE_UNLOCK (self);
}
