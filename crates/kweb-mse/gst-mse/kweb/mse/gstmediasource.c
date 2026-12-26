/* GStreamer
 *
 * SPDX-License-Identifier: LGPL-2.1
 *
 * Copyright (C) 2013 Google Inc. All rights reserved.
 * Copyright (C) 2013 Orange
 * Copyright (C) 2013-2017 Apple Inc. All rights reserved.
 * Copyright (C) 2014 Sebastian Dröge <sebastian@centricular.com>
 * Copyright (C) 2015, 2016 Igalia, S.L
 * Copyright (C) 2015, 2016 Metrological Group B.V.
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
 * SECTION:gstmediasource
 * @title: KwebMediaSource
 * @short_description: Media Source
 * @symbols:
 * - KwebMediaSource
 *
 * #KwebMediaSource is the entry point into the W3C Media Source API. It offers
 * functionality similar to #GstAppSrc for client-side web or JavaScript
 * applications decoupling the source of media from its processing and playback.
 *
 * To interact with a Media Source, connect it to a #KwebMseSrc that is in some
 * #GstPipeline using kweb_media_source_attach(). Then create at least one
 * #KwebSourceBuffer using kweb_media_source_add_source_buffer(). Finally, feed
 * some media data to the Source Buffer(s) using
 * kweb_source_buffer_append_buffer() and play the pipeline.
 *
 * Since: 1.24
 */

/**
 * KwebMediaSource:
 * Since: 1.24
 */

#ifdef HAVE_CONFIG_H
#include "config.h"
#endif

#include <kweb/mse/mse-enumtypes.h>
#include "gstmediasource.h"
#include "gstmediasource-private.h"

#include "gstmselogging-private.h"
#include "gstmsemediatype-private.h"
#include "gstsourcebuffer-private.h"
#include "gstsourcebufferlist-private.h"

#include "gstmsesrc.h"
#include "gstmsesrc-private.h"

G_DEFINE_TYPE (KwebMediaSource, kweb_media_source, GST_TYPE_OBJECT);
G_DEFINE_QUARK (kweb_media_source_error_quark, kweb_media_source_error);

enum
{
  PROP_0,

  PROP_SOURCE_BUFFERS,
  PROP_ACTIVE_SOURCE_BUFFERS,
  PROP_READY_STATE,
  PROP_POSITION,
  PROP_DURATION,

  N_PROPS,
};

typedef enum
{
  ON_SOURCE_OPEN,
  ON_SOURCE_ENDED,
  ON_SOURCE_CLOSE,

  N_SIGNALS,
} MediaSourceEvent;

typedef struct
{
  GstDataQueueItem item;
  MediaSourceEvent event;
} MediaSourceEventItem;

static GParamSpec *properties[N_PROPS];
static guint signals[N_SIGNALS];

#define DEFAULT_READY_STATE KWEB_MEDIA_SOURCE_READY_STATE_CLOSED
#define DEFAULT_POSITION    GST_CLOCK_TIME_NONE
#define DEFAULT_DURATION    GST_CLOCK_TIME_NONE

static void rebuild_active_source_buffers_unlocked (KwebMediaSource * self);
static void detach (KwebMediaSource * self);

/**
 * kweb_media_source_is_type_supported:
 * @type: (transfer none): A MIME type value
 *
 * Determines whether the current Media Source configuration can process media
 * of the supplied @type.
 *
 * Returns: `TRUE` when supported, `FALSE` otherwise
 *
 * Since: 1.24
 */
gboolean
kweb_media_source_is_type_supported (const gchar * type)
{
  kweb_mse_init_logging ();
  g_return_val_if_fail (type != NULL, FALSE);

  if (g_strcmp0 (type, "") == 0) {
    return FALSE;
  }

  KwebMediaSourceMediaType media_type = KWEB_MEDIA_SOURCE_MEDIA_TYPE_INIT;
  if (!kweb_media_source_media_type_parse (&media_type, type)) {
    return FALSE;
  }

  gboolean supported = kweb_media_source_media_type_is_supported (&media_type);

  kweb_media_source_media_type_reset (&media_type);

  return supported;
}

/**
 * kweb_media_source_new:
 *
 * Creates a new #KwebMediaSource instance. The instance is in the
 * %KWEB_MEDIA_SOURCE_READY_STATE_CLOSED state and is not associated with any
 * media player.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-constructor)
 *
 * Returns: (transfer full): a new #KwebMediaSource instance
 * Since: 1.24
 */
KwebMediaSource *
kweb_media_source_new (void)
{
  kweb_mse_init_logging ();
  return g_object_ref_sink (g_object_new (KWEB_TYPE_MEDIA_SOURCE, NULL));
}

static inline void
empty_buffers (KwebMediaSource * self)
{
  for (guint i = 0;; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (self->buffers, i);
    if (buf == NULL) {
      break;
    }
    /* kweb: its feeds end (see kweb_source_buffer_cancel_feeds). */
    kweb_source_buffer_cancel_feeds (buf);
    gst_object_unparent (GST_OBJECT_CAST (buf));
    gst_object_unref (buf);
  }
  kweb_source_buffer_list_remove_all (self->buffers);
}

static void
kweb_media_source_dispose (GObject * object)
{
  KwebMediaSource *self = (KwebMediaSource *) object;

  detach (self);

  g_clear_object (&self->active_buffers);

  if (self->buffers) {
    empty_buffers (self);
  }
  gst_clear_object (&self->buffers);

  gst_clear_object (&self->event_queue);

  G_OBJECT_CLASS (kweb_media_source_parent_class)->dispose (object);
}

static void
kweb_media_source_get_property (GObject * object, guint prop_id, GValue * value,
    GParamSpec * pspec)
{
  KwebMediaSource *self = KWEB_MEDIA_SOURCE (object);

  switch (prop_id) {
    case PROP_SOURCE_BUFFERS:
      g_value_take_object (value, kweb_media_source_get_source_buffers (self));
      break;
    case PROP_ACTIVE_SOURCE_BUFFERS:
      g_value_take_object (value,
          kweb_media_source_get_active_source_buffers (self));
      break;
    case PROP_READY_STATE:
      g_value_set_enum (value, kweb_media_source_get_ready_state (self));
      break;
    case PROP_POSITION:
      g_value_set_uint64 (value, kweb_media_source_get_position (self));
      break;
    case PROP_DURATION:
      g_value_set_uint64 (value, kweb_media_source_get_duration (self));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
  }
}

static void
kweb_media_source_set_property (GObject * object, guint prop_id,
    const GValue * value, GParamSpec * pspec)
{
  KwebMediaSource *self = KWEB_MEDIA_SOURCE (object);

  switch (prop_id) {
    case PROP_DURATION:{
      GstClockTime duration = (GstClockTime) g_value_get_uint64 (value);
      kweb_media_source_set_duration (self, duration, NULL);
      break;
    }
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
  }
}

static void
kweb_media_source_class_init (KwebMediaSourceClass * klass)
{
  GObjectClass *oclass = G_OBJECT_CLASS (klass);

  oclass->dispose = GST_DEBUG_FUNCPTR (kweb_media_source_dispose);
  oclass->get_property = GST_DEBUG_FUNCPTR (kweb_media_source_get_property);
  oclass->set_property = GST_DEBUG_FUNCPTR (kweb_media_source_set_property);

  /**
   * KwebMediaSource:source-buffers:
   *
   * A #KwebSourceBufferList of every #KwebSourceBuffer in this Media Source
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-sourcebuffers)
   *
   * Since: 1.24
   */
  properties[PROP_SOURCE_BUFFERS] = g_param_spec_object ("source-buffers",
      "Source Buffers",
      "A SourceBufferList of all SourceBuffers in this Media Source",
      KWEB_TYPE_SOURCE_BUFFER_LIST, G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  /**
   * KwebMediaSource:active-source-buffers:
   *
   * A #KwebSourceBufferList of every #KwebSourceBuffer in this Media Source that
   * is considered active
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-activesourcebuffers)
   *
   * Since: 1.24
   */
  properties[PROP_ACTIVE_SOURCE_BUFFERS] =
      g_param_spec_object ("active-source-buffers", "Active Source Buffers",
      "A SourceBufferList of all SourceBuffers that are active in this Media Source",
      KWEB_TYPE_SOURCE_BUFFER_LIST, G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  /**
   * KwebMediaSource:ready-state:
   *
   * The Ready State of the Media Source
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-readystate)
   *
   * Since: 1.24
   */
  properties[PROP_READY_STATE] = g_param_spec_enum ("ready-state",
      "Ready State",
      "The Ready State of the Media Source",
      KWEB_TYPE_MEDIA_SOURCE_READY_STATE, DEFAULT_READY_STATE, G_PARAM_READABLE |
      G_PARAM_STATIC_STRINGS);

  /**
   * KwebMediaSource:position:
   *
   * The position of the player consuming from the Media Source
   *
   * Since: 1.24
   */
  properties[PROP_POSITION] = g_param_spec_uint64 ("position",
      "Position",
      "The Position of the Media Source as a GstClockTime",
      GST_CLOCK_TIME_NONE, G_MAXUINT64, DEFAULT_DURATION, G_PARAM_READWRITE |
      G_PARAM_STATIC_STRINGS);

  /**
   * KwebMediaSource:duration:
   *
   * The Duration of the Media Source as a #GstClockTime
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-duration)
   *
   * Since: 1.24
   */
  properties[PROP_DURATION] = g_param_spec_uint64 ("duration",
      "Duration",
      "The Duration of the Media Source as a GstClockTime",
      GST_CLOCK_TIME_NONE, G_MAXUINT64, DEFAULT_DURATION, G_PARAM_READWRITE |
      G_PARAM_STATIC_STRINGS);

  g_object_class_install_properties (oclass, N_PROPS, properties);

  /**
   * KwebMediaSource::on-source-open:
   * @self: The #KwebMediaSource that has just opened
   *
   * Emitted when @self has been opened.
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-onsourceopen)
   *
   * Since: 1.24
   */
  signals[ON_SOURCE_OPEN] = g_signal_new ("on-source-open",
      G_TYPE_FROM_CLASS (klass),
      G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);

  /**
   * KwebMediaSource::on-source-ended:
   * @self: The #KwebMediaSource that has just ended
   *
   * Emitted when @self has ended, normally through
   * kweb_media_source_end_of_stream().
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-onsourceended)
   *
   * Since: 1.24
   */
  signals[ON_SOURCE_ENDED] = g_signal_new ("on-source-ended",
      G_TYPE_FROM_CLASS (klass),
      G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);

  /**
   * KwebMediaSource::on-source-closed:
   * @self: The #KwebMediaSource that has just closed
   *
   * Emitted when @self has closed, normally when detached from a #KwebMseSrc.
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-onsourceclose)
   *
   * Since: 1.24
   */
  signals[ON_SOURCE_CLOSE] = g_signal_new ("on-source-close",
      G_TYPE_FROM_CLASS (klass),
      G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);

}

static inline void
reset_live_seekable_range (KwebMediaSource * self)
{
  self->live_seekable_range.start = 0;
  self->live_seekable_range.end = 0;
}

static inline gboolean
is_updating (KwebMediaSource * self)
{
  for (guint i = 0;; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (self->buffers, i);
    if (buf == NULL)
      break;
    gboolean updating = kweb_source_buffer_get_updating (buf);
    gst_object_unref (buf);
    if (updating) {
      return TRUE;
    }
  }
  return FALSE;
}

static inline gboolean
is_attached (KwebMediaSource * self)
{
  return KWEB_IS_MSE_SRC (self->element);
}

/* kweb: these three used the element without a lock or a reference, while another
 * thread may detach the media source; and the element is told with no lock held. */
static inline void
network_error (KwebMediaSource * self)
{
  KwebMseSrc *element = kweb_media_source_get_source_element (self);
  if (KWEB_IS_MSE_SRC (element)) {
    kweb_mse_src_network_error (element);
  }
  gst_clear_object (&element);
}

static inline void
decode_error (KwebMediaSource * self)
{
  KwebMseSrc *element = kweb_media_source_get_source_element (self);
  if (KWEB_IS_MSE_SRC (element)) {
    kweb_mse_src_decode_error (element);
  }
  gst_clear_object (&element);
}

static inline void
update_duration (KwebMediaSource * self)
{
  GST_OBJECT_LOCK (self);
  KwebMseSrc *element = is_attached (self) ? gst_object_ref (self->element) : NULL;
  GstClockTime duration = self->duration;
  GST_OBJECT_UNLOCK (self);
  if (element != NULL) {
    kweb_mse_src_set_duration (element, duration);
    gst_object_unref (element);
  }
}

static void
schedule_event (KwebMediaSource * self, MediaSourceEvent event)
{
  MediaSourceEventItem item = {
    .item = {.destroy = g_free,.visible = TRUE,.size = 1,.object = NULL},
    .event = event,
  };

  kweb_mse_event_queue_push (self->event_queue, g_memdup2 (&item,
          sizeof (MediaSourceEventItem)));
}

static void
dispatch_event (MediaSourceEventItem * item, KwebMediaSource * self)
{
  g_signal_emit (self, signals[item->event], 0);
}

static void
kweb_media_source_init (KwebMediaSource * self)
{
  self->buffers = kweb_source_buffer_list_new ();
  self->active_buffers = kweb_source_buffer_list_new ();
  self->ready_state = DEFAULT_READY_STATE;
  self->duration = DEFAULT_DURATION;
  self->parked_position = GST_CLOCK_TIME_NONE;
  reset_live_seekable_range (self);
  self->element = NULL;
  self->event_queue =
      kweb_mse_event_queue_new ((KwebMseEventQueueCallback) dispatch_event, self);
}

/**
 * kweb_media_source_attach:
 * @self: #KwebMediaSource instance
 * @element: (transfer none): #KwebMseSrc source Element
 *
 * Associates @self with @element.
 * Normally, the Element will be part of a #GstPipeline that plays back the data
 * submitted to the Media Source's Source Buffers.
 *
 * #KwebMseSrc is a special source element that is designed to consume media from
 * a #KwebMediaSource.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dfn-attaching-to-a-media-element)
 *
 * Since: 1.24
 */
void
kweb_media_source_attach (KwebMediaSource * self, KwebMseSrc * element)
{
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE (self));
  g_return_if_fail (KWEB_IS_MSE_SRC (element));

  GST_OBJECT_LOCK (self);
  gboolean attached = is_attached (self);
  GST_OBJECT_UNLOCK (self);
  if (attached) {
    detach (self);
  }

  GST_OBJECT_LOCK (self);
  self->element = gst_object_ref (element);
  self->parked_position = GST_CLOCK_TIME_NONE;
  kweb_mse_src_attach (element, self);

  self->ready_state = KWEB_MEDIA_SOURCE_READY_STATE_OPEN;
  GST_OBJECT_UNLOCK (self);

  schedule_event (self, ON_SOURCE_OPEN);
}

/**
 * kweb_media_source_park:
 * @self: #KwebMediaSource instance
 * @position: where playback stands
 *
 * kweb: Lets go of the source element and stays as it is: open or ended, with its
 * source buffers and all they hold, which can be appended to and asked as before.
 * For a player that frees its pipeline while it stands still (a paused video's
 * decoder and decoded pictures are most of what it takes) and makes it anew when
 * it is played again: kweb_media_source_attach_again(). Detaching closes the media
 * source and empties it, and a page cannot be asked to hand everything over a
 * second time.
 */
void
kweb_media_source_park (KwebMediaSource * self, GstClockTime position)
{
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE (self));

  GST_OBJECT_LOCK (self);
  KwebMseSrc *element = g_steal_pointer (&self->element);
  self->parked_position = position;
  GST_OBJECT_UNLOCK (self);

  if (KWEB_IS_MSE_SRC (element)) {
    kweb_mse_src_detach (element);
  }
  gst_clear_object (&element);
}

/**
 * kweb_media_source_attach_again:
 * @self: #KwebMediaSource instance
 * @element: (transfer none): a new #KwebMseSrc
 * @position: where playback is to go on
 *
 * kweb: Gives a parked media source (kweb_media_source_park()) its new source
 * element. Nothing of the media source changes and no event tells of it; the
 * element starts at @position and is given the streams there are once it runs. A
 * media source that is closed is attached as by kweb_media_source_attach().
 */
void
kweb_media_source_attach_again (KwebMediaSource * self, KwebMseSrc * element,
    GstClockTime position)
{
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE (self));
  g_return_if_fail (KWEB_IS_MSE_SRC (element));

  GST_OBJECT_LOCK (self);
  if (self->ready_state == KWEB_MEDIA_SOURCE_READY_STATE_CLOSED) {
    GST_OBJECT_UNLOCK (self);
    kweb_media_source_attach (self, element);
    return;
  }
  KwebMseSrc *before = g_steal_pointer (&self->element);
  self->element = gst_object_ref (element);
  self->parked_position = GST_CLOCK_TIME_NONE;
  GstClockTime duration = self->duration;
  GST_OBJECT_UNLOCK (self);

  if (KWEB_IS_MSE_SRC (before)) {
    kweb_mse_src_detach (before);
  }
  gst_clear_object (&before);

  kweb_mse_src_attach_at (element, self, position);
  kweb_mse_src_set_duration (element, duration);
}

/* kweb: this was all done with the media source's lock held. Letting go of a source
 * buffer takes that one's lock, and ends its threads if nobody else has it: a thread
 * that held the source buffer's lock and wanted the media source's (an append that
 * failed at that moment) and the page's thread, in here, waited for each other for
 * ever. Closed under the lock, after which nothing is added; the rest without. */
static void
detach (KwebMediaSource * self)
{
  GST_OBJECT_LOCK (self);
  g_atomic_int_set ((gint *) & self->ready_state,
      KWEB_MEDIA_SOURCE_READY_STATE_CLOSED);
  self->duration = GST_CLOCK_TIME_NONE;
  KwebMseSrc *element = g_steal_pointer (&self->element);
  if (self->active_buffers != NULL) {
    /* (Under the lock, see rebuild_active_source_buffers_unlocked. Not their end: the
     * other list has them too.) */
    kweb_source_buffer_list_remove_all (self->active_buffers);
  }
  GST_OBJECT_UNLOCK (self);

  if (KWEB_IS_MSE_SRC (element)) {
    kweb_mse_src_set_duration (element, GST_CLOCK_TIME_NONE);
  }
  if (self->buffers != NULL) {
    empty_buffers (self);
  }
  if (KWEB_IS_MSE_SRC (element)) {
    kweb_mse_src_detach (element);
  }
  gst_clear_object (&element);

  schedule_event (self, ON_SOURCE_CLOSE);
}

/**
 * kweb_media_source_detach:
 * @self: #KwebMediaSource instance
 *
 * Detaches @self from any #KwebMseSrc element that it may be associated with.
 *
 * Since: 1.24
 */
void
kweb_media_source_detach (KwebMediaSource * self)
{
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE (self));

  detach (self);
}

/**
 * kweb_media_source_get_source_element:
 * @self: #KwebMediaSource instance
 *
 * Gets the #KwebMseSrc currently attached to @self or `NULL` if there is none.
 *
 * Returns: (transfer full) (nullable): a #KwebMseSrc instance or `NULL`
 */
KwebMseSrc *
kweb_media_source_get_source_element (KwebMediaSource * self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), NULL);
  GST_OBJECT_LOCK (self);
  KwebMseSrc *element = self->element == NULL ? NULL
      : gst_object_ref (self->element);
  GST_OBJECT_UNLOCK (self);
  return element;
}

void
kweb_media_source_open (KwebMediaSource * self)
{
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE (self));
  /* kweb: only one that has ended opens again (its source buffers ask for it); one
   * that was closed meanwhile stays closed. */
  if (g_atomic_int_compare_and_exchange ((gint *) & self->ready_state,
          KWEB_MEDIA_SOURCE_READY_STATE_ENDED,
          KWEB_MEDIA_SOURCE_READY_STATE_OPEN)) {
    schedule_event (self, ON_SOURCE_OPEN);
  }
}

/**
 * kweb_media_source_get_source_buffers:
 * @self: #KwebMediaSource instance
 *
 * Gets a #KwebSourceBufferList containing all the Source Buffers currently
 * associated with this Media Source. This object will reflect any future
 * changes to the parent Media Source as well.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-sourcebuffers)
 *
 * Returns: (transfer full): a #KwebSourceBufferList instance
 * Since: 1.24
 */
KwebSourceBufferList *
kweb_media_source_get_source_buffers (KwebMediaSource * self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), NULL);
  return g_object_ref (self->buffers);
}

/**
 * kweb_media_source_get_active_source_buffers:
 * @self: #KwebMediaSource instance
 *
 * Gets a #KwebSourceBufferList containing all the Source Buffers currently
 * associated with this Media Source that are considered "active."
 * For a Source Buffer to be considered active, either its video track is
 * selected, its audio track is enabled, or its text track is visible or hidden.
 * This object will reflect any future changes to the parent Media Source as
 * well.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-activesourcebuffers)
 *
 * Returns: (transfer full): a new #KwebSourceBufferList instance
 * Since: 1.24
 */
KwebSourceBufferList *
kweb_media_source_get_active_source_buffers (KwebMediaSource * self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), NULL);
  return g_object_ref (self->active_buffers);
}

/**
 * kweb_media_source_get_ready_state:
 * @self: #KwebMediaSource instance
 *
 * Gets the current Ready State of the Media Source.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-readystate)
 *
 * Returns: the current #KwebMediaSourceReadyState value
 * Since: 1.24
 */
KwebMediaSourceReadyState
kweb_media_source_get_ready_state (KwebMediaSource * self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), DEFAULT_READY_STATE);

  /* kweb: read without the lock. Source buffers ask this while they hold their own
   * locks, and whoever holds this one may be waiting for theirs. */
  return (KwebMediaSourceReadyState) g_atomic_int_get ((gint *) & self->ready_state);
}

/**
 * kweb_media_source_get_position:
 * @self: #KwebMediaSource instance
 *
 * Gets the current playback position of the Media Source.
 *
 * Returns: the current playback position as a #GstClockTime
 * Since: 1.24
 */
GstClockTime
kweb_media_source_get_position (KwebMediaSource * self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), DEFAULT_POSITION);

  /* kweb: the element is asked without the lock held: its answer comes from the
   * pipeline, which may take its time. */
  GST_OBJECT_LOCK (self);
  KwebMseSrc *element = is_attached (self) ? gst_object_ref (self->element) : NULL;
  /* kweb: a parked media source is where it was parked. An append asks, to know
   * what it may drop to make room. */
  GstClockTime position = self->parked_position;
  GST_OBJECT_UNLOCK (self);

  if (element != NULL) {
    GstClockTime of_element = kweb_mse_src_get_position (element);
    if (GST_CLOCK_TIME_IS_VALID (of_element)) {
      position = of_element;
    }
    gst_object_unref (element);
  }

  return position;
}

/**
 * kweb_media_source_get_duration:
 * @self: #KwebMediaSource instance
 *
 * Gets the current duration of @self.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-duration)
 *
 * Returns: the current duration as a #GstClockTime
 * Since: 1.24
 */
GstClockTime
kweb_media_source_get_duration (KwebMediaSource * self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), DEFAULT_DURATION);

  GST_OBJECT_LOCK (self);
  GstClockTime duration =
      self->ready_state ==
      KWEB_MEDIA_SOURCE_READY_STATE_CLOSED ? GST_CLOCK_TIME_NONE :
      self->duration;
  GST_OBJECT_UNLOCK (self);

  return duration;
}

/**
 * kweb_media_source_set_duration:
 * @self: #KwebMediaSource instance
 * @duration: The new duration to apply to @self.
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Sets the duration of @self.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-duration)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_media_source_set_duration (KwebMediaSource * self, GstClockTime duration,
    GError ** error)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), FALSE);

  GST_OBJECT_LOCK (self);
  self->duration = duration;
  GST_OBJECT_UNLOCK (self);
  update_duration (self);

  g_object_notify_by_pspec (G_OBJECT (self), properties[PROP_DURATION]);
  return TRUE;
}

static void
on_received_init_segment (G_GNUC_UNUSED KwebSourceBuffer * source_buffer,
    gpointer user_data)
{
  KwebMediaSource *self = KWEB_MEDIA_SOURCE (user_data);

  GST_OBJECT_LOCK (self);

  if (!is_attached (self)) {
    GST_DEBUG_OBJECT (self, "received init segment while detached, ignoring");
    GST_OBJECT_UNLOCK (self);
    return;
  }

  /* kweb: the source buffers are asked for their tracks without the media source's
   * lock held, for the same reason as in kweb_media_source_seek. */
  KwebMseSrc *element = gst_object_ref (self->element);
  GST_OBJECT_UNLOCK (self);

  GPtrArray *all_tracks = g_ptr_array_new ();

  for (guint i = 0;; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (self->buffers, i);
    if (buf == NULL) {
      break;
    }
    GPtrArray *tracks = kweb_source_buffer_get_all_tracks (buf);
    g_ptr_array_extend (all_tracks, tracks, NULL, NULL);
    g_ptr_array_unref (tracks);
    kweb_mse_let_go (buf);
  }

  kweb_mse_src_emit_streams (element,
      (KwebMediaSourceTrack **) all_tracks->pdata, all_tracks->len);

  gst_object_unref (element);
  g_ptr_array_unref (all_tracks);
}

static void
on_duration_changed (G_GNUC_UNUSED KwebSourceBuffer * source_buffer,
    gpointer user_data)
{
  KwebMediaSource *self = KWEB_MEDIA_SOURCE (user_data);
  GstClockTime current = self->duration;
  GstClockTime max = 0;
  for (guint i = 0;; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (self->buffers, i);
    if (buf == NULL) {
      break;
    }
    GstClockTime duration = kweb_source_buffer_get_duration (buf);
    if (GST_CLOCK_TIME_IS_VALID (duration)) {
      max = MAX (max, duration);
    }
    kweb_mse_let_go (buf);
  }
  /* kweb: (none says one: there is none, not one of 0) */
  if (current == max || max == 0) {
    return;
  }
  /* kweb: the length a stream says it has is the media source's length only while
   * the media source has none (the standard's "initialization segment received", step
   * 2). This set it whenever a stream said one, and so undid what a page had set. */
  if (GST_CLOCK_TIME_IS_VALID (current)) {
    return;
  }
  GST_DEBUG_OBJECT (self, "updating %" GST_TIMEP_FORMAT "=>%" GST_TIMEP_FORMAT,
      &current, &max);
  kweb_media_source_set_duration (self, max, NULL);
}

static GHashTable *
source_buffer_list_as_set (KwebSourceBufferList * list)
{
  GHashTable *buffers = g_hash_table_new_full (g_direct_hash, g_direct_equal,
      gst_object_unref, NULL);
  for (guint i = 0;; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (list, i);
    if (buf == NULL) {
      break;
    }
    g_hash_table_add (buffers, buf);
  }
  return buffers;
}

static void
rebuild_active_source_buffers_unlocked (KwebMediaSource * self)
{
  /* kweb: a media source that is closed has none (see detach). */
  if (self->ready_state == KWEB_MEDIA_SOURCE_READY_STATE_CLOSED) {
    return;
  }
  GST_DEBUG_OBJECT (self, "rebuilding active source buffers");
  GHashTable *previously_active =
      source_buffer_list_as_set (self->active_buffers);

  kweb_source_buffer_list_notify_freeze (self->active_buffers);
  kweb_source_buffer_list_remove_all (self->active_buffers);

  gboolean added = FALSE;
  gboolean removed = FALSE;

  for (guint i = 0;; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (self->buffers, i);
    if (buf == NULL) {
      break;
    }
    if (kweb_source_buffer_get_active (buf)) {
      kweb_source_buffer_list_append (self->active_buffers, buf);
      added |= !g_hash_table_contains (previously_active, buf);
    } else {
      kweb_source_buffer_list_append (self->active_buffers, buf);
      removed |= g_hash_table_contains (previously_active, buf);
    }
    gst_object_unref (buf);
  }
  g_hash_table_unref (previously_active);

  kweb_source_buffer_list_notify_cancel (self->active_buffers);
  kweb_source_buffer_list_notify_thaw (self->active_buffers);

  if (added) {
    GST_DEBUG_OBJECT (self, "notifying active source buffer added");
    kweb_source_buffer_list_notify_added (self->active_buffers);
  }
  if (removed) {
    GST_DEBUG_OBJECT (self, "notifying active source buffer removed");
    kweb_source_buffer_list_notify_removed (self->active_buffers);
  }
}

static void
on_active_state_changed (KwebSourceBuffer * source_buffer, gpointer user_data)
{
  KwebMediaSource *self = KWEB_MEDIA_SOURCE (user_data);

  GST_OBJECT_LOCK (self);
  rebuild_active_source_buffers_unlocked (self);
  GST_OBJECT_UNLOCK (self);
}

/**
 * kweb_media_source_add_source_buffer:
 * @self: #KwebMediaSource instance
 * @type: (transfer none): A MIME type describing the format of the incoming media
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Add a #KwebSourceBuffer to this #KwebMediaSource of the specified media type.
 * The Media Source must be in the #KwebMediaSourceReadyState %KWEB_MEDIA_SOURCE_READY_STATE_OPEN.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-addsourcebuffer)
 *
 * Returns: (transfer full): a new #KwebSourceBuffer instance on success, otherwise `NULL`
 * Since: 1.24
 */
KwebSourceBuffer *
kweb_media_source_add_source_buffer (KwebMediaSource * self, const gchar * type,
    GError ** error)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), NULL);
  g_return_val_if_fail (type != NULL, NULL);

  if (g_strcmp0 (type, "") == 0) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_TYPE,
        "supplied content type is empty");
    return NULL;
  }

  if (!kweb_media_source_is_type_supported (type)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_NOT_SUPPORTED,
        "unsupported content type");
    return NULL;
  }

  GST_OBJECT_LOCK (self);

  if (self->ready_state != KWEB_MEDIA_SOURCE_READY_STATE_OPEN) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "media source is not open");
    goto error;
  }

  KwebSourceBufferCallbacks callbacks = {
    .duration_changed = on_duration_changed,
    .received_init_segment = on_received_init_segment,
    .active_state_changed = on_active_state_changed,
  };

  GError *source_buffer_error = NULL;
  KwebSourceBuffer *buf = kweb_source_buffer_new_with_callbacks (type,
      GST_OBJECT (self), &callbacks, self, &source_buffer_error);
  if (source_buffer_error) {
    g_propagate_prefixed_error (error, source_buffer_error,
        "failed to create source buffer");
    gst_clear_object (&buf);
    goto error;
  }

  kweb_source_buffer_list_append (self->buffers, buf);

  GST_OBJECT_UNLOCK (self);

  return buf;

error:
  GST_OBJECT_UNLOCK (self);
  return NULL;
}

/**
 * kweb_media_source_remove_source_buffer:
 * @self: #KwebMediaSource instance
 * @buffer: (transfer none): #KwebSourceBuffer instance
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Remove @buffer from @self.
 *
 * @buffer must have been created as a child of @self and @self must be in the
 * #KwebMediaSourceReadyState %KWEB_MEDIA_SOURCE_READY_STATE_OPEN.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-removesourcebuffer)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_media_source_remove_source_buffer (KwebMediaSource * self,
    KwebSourceBuffer * buffer, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), FALSE);
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (buffer), FALSE);

  GST_OBJECT_LOCK (self);

  if (!kweb_source_buffer_list_contains (self->buffers, buffer)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_NOT_FOUND,
        "the supplied source buffer was not found in this media source");
    goto error;
  }

  /* kweb: from here without the lock: this waits for the source buffer's threads, which
   * take it (see detach). */
  GST_OBJECT_UNLOCK (self);

  if (kweb_source_buffer_get_updating (buffer))
    kweb_source_buffer_teardown (buffer);
  /* kweb: its feeds end (see kweb_source_buffer_cancel_feeds). */
  kweb_source_buffer_cancel_feeds (buffer);

  /* (From both lists at once: the one is made anew from the other, under this lock.) */
  gst_object_ref (buffer);
  GST_OBJECT_LOCK (self);
  kweb_source_buffer_list_remove (self->active_buffers, buffer);
  kweb_source_buffer_list_remove (self->buffers, buffer);
  GST_OBJECT_UNLOCK (self);

  gst_object_unparent (GST_OBJECT (buffer));
  gst_object_unref (buffer);

  return TRUE;

error:
  GST_OBJECT_UNLOCK (self);
  return FALSE;
}

static void
abort_all_source_buffers (KwebMediaSource * self)
{
  for (guint i = 0;; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (self->buffers, i);
    if (buf == NULL) {
      return;
    }
    GST_LOG_OBJECT (self, "shutting down %" GST_PTR_FORMAT, buf);
    kweb_source_buffer_abort (buf, NULL);
    gst_object_unref (buf);
  }
}

/**
 * kweb_media_source_end_of_stream:
 * @self: #KwebMediaSource instance
 * @eos_error: The error type, if any
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Mark @self as reaching the end of stream, disallowing new data inputs.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-endofstream)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_media_source_end_of_stream (KwebMediaSource * self,
    KwebMediaSourceEOSError eos_error, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), FALSE);

  GST_OBJECT_LOCK (self);

  if (self->ready_state != KWEB_MEDIA_SOURCE_READY_STATE_OPEN) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "media source is not open");
    goto error;
  }

  /* kweb: only for a page that says it is done. A piece that could not be read ends the
   * stream whatever the other source buffers are at (the standard's "append error"):
   * with sound being appended at that moment, a broken picture went unreported. */
  if (eos_error == KWEB_MEDIA_SOURCE_EOS_ERROR_NONE && is_updating (self)) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "some buffers are still updating");
    goto error;
  }

  self->ready_state = KWEB_MEDIA_SOURCE_READY_STATE_ENDED;
  schedule_event (self, ON_SOURCE_ENDED);

  GST_OBJECT_UNLOCK (self);

  switch (eos_error) {
    case KWEB_MEDIA_SOURCE_EOS_ERROR_NETWORK:
      network_error (self);
      break;
    case KWEB_MEDIA_SOURCE_EOS_ERROR_DECODE:
      decode_error (self);
      break;
    default:
      /* kweb: the length is where the buffers end now (the standard's "end of
       * stream", step 3.1), which this left undone. */
      {
        GstClockTime end = 0;
        for (guint i = 0;; i++) {
          KwebSourceBuffer *buf = kweb_source_buffer_list_index (self->buffers, i);
          if (buf == NULL) {
            break;
          }
          GArray *buffered = kweb_source_buffer_get_buffered (buf, NULL);
          if (buffered != NULL) {
            if (buffered->len > 0) {
              KwebSourceBufferInterval *last = &g_array_index (buffered,
                  KwebSourceBufferInterval, buffered->len - 1);
              end = MAX (end, last->end);
            }
            g_array_unref (buffered);
          }
          gst_object_unref (buf);
        }
        if (end > 0) {
          GST_OBJECT_LOCK (self);
          self->duration = end;
          GST_OBJECT_UNLOCK (self);
        }
      }
      update_duration (self);
      abort_all_source_buffers (self);
      break;
  }

  return TRUE;

error:
  GST_OBJECT_UNLOCK (self);
  return FALSE;
}

/**
 * kweb_media_source_set_live_seekable_range:
 * @self: #KwebMediaSource instance
 * @start: The earliest point in the stream considered seekable
 * @end: The latest point in the stream considered seekable
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Set the live seekable range for @self. This range informs the component
 * playing this Media Source what it can allow the user to seek through.
 *
 * If the ready state is not %KWEB_MEDIA_SOURCE_READY_STATE_OPEN, or the supplied
 * @start time is later than @end it will fail and set an error.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-setliveseekablerange)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_media_source_set_live_seekable_range (KwebMediaSource * self,
    GstClockTime start, GstClockTime end, GError ** error)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), FALSE);

  GST_OBJECT_LOCK (self);

  if (self->ready_state != KWEB_MEDIA_SOURCE_READY_STATE_OPEN) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "media source is not open");
    goto error;
  }

  if (start > end) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_TYPE,
        "bad time range: start must be earlier than end");
    goto error;
  }

  self->live_seekable_range.start = start;
  self->live_seekable_range.end = end;

  GST_OBJECT_UNLOCK (self);

  return TRUE;

error:
  GST_OBJECT_UNLOCK (self);
  return FALSE;
}

/**
 * kweb_media_source_clear_live_seekable_range:
 * @self: #KwebMediaSource instance
 * @error: (out) (optional) (nullable) (transfer full): the resulting error or `NULL`
 *
 * Clear the live seekable range for @self. This will inform the component
 * playing this Media Source that there is no seekable time range.
 *
 * If the ready state is not %KWEB_MEDIA_SOURCE_READY_STATE_OPEN, it will fail
 * and set an error.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-mediasource-clearliveseekablerange)
 *
 * Returns: `TRUE` on success, `FALSE` otherwise
 * Since: 1.24
 */
gboolean
kweb_media_source_clear_live_seekable_range (KwebMediaSource * self,
    GError ** error)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE (self), FALSE);

  GST_OBJECT_LOCK (self);

  if (self->ready_state != KWEB_MEDIA_SOURCE_READY_STATE_OPEN) {
    g_set_error (error,
        KWEB_MEDIA_SOURCE_ERROR, KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
        "media source is not open");
    goto error;
  }

  reset_live_seekable_range (self);

  GST_OBJECT_UNLOCK (self);

  return TRUE;

error:
  GST_OBJECT_UNLOCK (self);
  return FALSE;
}

/**
 * kweb_media_source_get_live_seekable_range:
 * @self: #KwebMediaSource instance
 * @range: (out caller-allocates) (transfer none): time range
 *
 * Get the live seekable range of @self. Will fill in the supplied @range with
 * the current live seekable range.
 *
 * Since: 1.24
 */
void
kweb_media_source_get_live_seekable_range (KwebMediaSource * self,
    KwebMediaSourceRange * range)
{
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE (self));
  g_return_if_fail (range != NULL);

  GST_OBJECT_LOCK (self);
  range->start = self->live_seekable_range.start;
  range->end = self->live_seekable_range.end;
  GST_OBJECT_UNLOCK (self);
}

void
kweb_media_source_seek (KwebMediaSource * self, GstClockTime time)
{
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE (self));

  /* kweb: this held the media source's lock while it took each source buffer's. An
   * append holds its source buffer's lock and asks the media source for its state,
   * which takes the media source's: a seek while a page appended, as a player does
   * when it changes the quality, stopped both for ever. The list of source buffers
   * has a lock of its own. */
  for (guint i = 0;; i++) {
    KwebSourceBuffer *buf = kweb_source_buffer_list_index (self->buffers, i);
    if (buf == NULL) {
      break;
    }
    kweb_source_buffer_seek (buf, time);
    gst_object_unref (buf);
  }
}
