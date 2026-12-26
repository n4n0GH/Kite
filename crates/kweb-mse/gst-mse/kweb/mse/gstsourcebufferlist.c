/* GStreamer
 *
 * SPDX-License-Identifier: LGPL-2.1
 *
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
 * SECTION:gstsourcebufferlist
 * @title: KwebSourceBufferList
 * @short_description: Source Buffer List
 * @include: mse/mse.h
 * @symbols:
 * - KwebSourceBufferList
 *
 * The Source Buffer List is a list of #KwebSourceBuffer<!-- -->s that can be
 * indexed numerically and monitored for changes. The list itself cannot be
 * modified through this interface, though the Source Buffers it holds can be
 * modified after retrieval.
 *
 * It is used by #KwebMediaSource to provide direct access to its child
 * #KwebSourceBuffer<!-- -->s through #KwebMediaSource:source-buffers as well as
 * informing clients which of the Source Buffers are active through
 * #KwebMediaSource:active-source-buffers.
 *
 * Since: 1.24
 */

#ifdef HAVE_CONFIG_H
#include "config.h"
#endif

#include "gstsourcebufferlist.h"
#include "gstsourcebufferlist-private.h"

#include "gstmseeventqueue-private.h"

typedef struct
{
  gboolean frozen;
  gboolean added;
  gboolean removed;
} PendingNotifications;

/**
 * KwebSourceBufferList:
 *
 * Since: 1.24
 */
struct _KwebSourceBufferList
{
  GstObject parent_instance;

  GPtrArray *buffers;

  KwebMseEventQueue *event_queue;

  PendingNotifications pending_notifications;
};

G_DEFINE_TYPE (KwebSourceBufferList, kweb_source_buffer_list, GST_TYPE_OBJECT);

enum
{
  PROP_0,
  PROP_LENGTH,
  N_PROPS,
};

typedef enum
{
  ON_SOURCEBUFFER_ADDED,
  ON_SOURCEBUFFER_REMOVED,
  N_SIGNALS,
} SourceBufferListEvent;

typedef struct
{
  GstDataQueueItem item;
  SourceBufferListEvent event;
} SourceBufferListEventItem;

static GParamSpec *properties[N_PROPS];
static guint signals[N_SIGNALS] = { 0 };

static guint
get_length_unlocked (KwebSourceBufferList * self)
{
  return self->buffers->len;
}

static gboolean
is_frozen (KwebSourceBufferList * self)
{
  return g_atomic_int_get (&self->pending_notifications.frozen);
}

static void
set_frozen (KwebSourceBufferList * self)
{
  g_atomic_int_set (&self->pending_notifications.frozen, TRUE);
}

static void
clear_frozen (KwebSourceBufferList * self)
{
  g_atomic_int_set (&self->pending_notifications.frozen, FALSE);
}

static void
set_pending_added (KwebSourceBufferList * self)
{
  g_atomic_int_set (&self->pending_notifications.added, TRUE);
}

static void
set_pending_removed (KwebSourceBufferList * self)
{
  g_atomic_int_set (&self->pending_notifications.removed, TRUE);
}

static gboolean
clear_pending_added (KwebSourceBufferList * self)
{
  return g_atomic_int_and (&self->pending_notifications.added, FALSE);
}

static gboolean
clear_pending_removed (KwebSourceBufferList * self)
{
  return g_atomic_int_and (&self->pending_notifications.removed, FALSE);
}

static void
schedule_event (KwebSourceBufferList * self, SourceBufferListEvent event)
{
  SourceBufferListEventItem item = {
    .item = {.destroy = g_free,.visible = TRUE,.size = 1,.object = NULL},
    .event = event,
  };

  kweb_mse_event_queue_push (self->event_queue, g_memdup2 (&item,
          sizeof (SourceBufferListEventItem)));
}

static void
dispatch_event (SourceBufferListEventItem * item, KwebSourceBufferList * self)
{
  g_signal_emit (self, signals[item->event], 0);
}

static void
call_source_buffer_added (KwebSourceBufferList * self)
{
  if (is_frozen (self)) {
    set_pending_added (self);
  } else {
    clear_pending_added (self);
    schedule_event (self, ON_SOURCEBUFFER_ADDED);
  }
}

static void
call_source_buffer_removed (KwebSourceBufferList * self)
{
  if (is_frozen (self)) {
    set_pending_removed (self);
  } else {
    clear_pending_removed (self);
    schedule_event (self, ON_SOURCEBUFFER_REMOVED);
  }
}

KwebSourceBufferList *
kweb_source_buffer_list_new (void)
{
  return gst_object_ref_sink (g_object_new (KWEB_TYPE_SOURCE_BUFFER_LIST, NULL));
}

static void
kweb_source_buffer_list_dispose (GObject * object)
{
  KwebSourceBufferList *self = (KwebSourceBufferList *) object;
  gst_clear_object (&self->event_queue);

  G_OBJECT_CLASS (kweb_source_buffer_list_parent_class)->dispose (object);
}

static void
kweb_source_buffer_list_finalize (GObject * object)
{
  KwebSourceBufferList *self = (KwebSourceBufferList *) object;

  g_clear_pointer (&self->buffers, g_ptr_array_unref);

  G_OBJECT_CLASS (kweb_source_buffer_list_parent_class)->finalize (object);
}

static void
kweb_source_buffer_list_get_property (GObject * object, guint prop_id, GValue
    * value, GParamSpec * pspec)
{
  KwebSourceBufferList *self = KWEB_SOURCE_BUFFER_LIST (object);

  switch (prop_id) {
    case PROP_LENGTH:
      g_value_set_uint (value, kweb_source_buffer_list_get_length (self));
      break;
    default:
      G_OBJECT_WARN_INVALID_PROPERTY_ID (object, prop_id, pspec);
  }
}

static void
kweb_source_buffer_list_class_init (KwebSourceBufferListClass * klass)
{
  GObjectClass *oclass = G_OBJECT_CLASS (klass);

  oclass->dispose = GST_DEBUG_FUNCPTR (kweb_source_buffer_list_dispose);
  oclass->finalize = GST_DEBUG_FUNCPTR (kweb_source_buffer_list_finalize);
  oclass->get_property =
      GST_DEBUG_FUNCPTR (kweb_source_buffer_list_get_property);

  /**
   * KwebSourceBufferList:length:
   *
   * The number of #KwebSourceBuffer<!-- -->s contained by this structure
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebufferlist-length)
   *
   * Since: 1.24
   */
  properties[PROP_LENGTH] = g_param_spec_ulong ("length",
      "Length",
      "The number of SourceBuffers contained by this structure",
      0, G_MAXULONG, 0, G_PARAM_READABLE | G_PARAM_STATIC_STRINGS);

  g_object_class_install_properties (oclass, N_PROPS, properties);

  /**
   * KwebSourceBufferList::on-sourcebuffer-added:
   * @self: The #KwebSourceBufferList that has just added a
   * #KwebSourceBuffer
   *
   * Emitted when a #KwebSourceBuffer has been added to this list.
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebufferlist-onaddsourcebuffer)
   *
   * Since: 1.24
   */
  signals[ON_SOURCEBUFFER_ADDED] = g_signal_new ("on-sourcebuffer-added",
      G_TYPE_FROM_CLASS (klass),
      G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);

  /**
   * KwebSourceBufferList::on-sourcebuffer-removed:
   * @self: The #KwebSourceBufferList that has just removed a
   * #KwebSourceBuffer
   *
   * Emitted when a #KwebSourceBuffer has been removed from this list.
   *
   * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebufferlist-onremovesourcebuffer)
   *
   * Since: 1.24
   */
  signals[ON_SOURCEBUFFER_REMOVED] = g_signal_new ("on-sourcebuffer-removed",
      G_TYPE_FROM_CLASS (klass),
      G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);
}

static void
kweb_source_buffer_list_init (KwebSourceBufferList * self)
{
  set_frozen (self);
  self->buffers = g_ptr_array_new_with_free_func (gst_object_unref);
  self->event_queue =
      kweb_mse_event_queue_new ((KwebMseEventQueueCallback) dispatch_event, self);
  clear_pending_added (self);
  clear_pending_removed (self);
  clear_frozen (self);
}

/**
 * kweb_source_buffer_list_index:
 * @self: #KwebSourceBufferList instance
 * @index: index of requested Source Buffer
 *
 * Retrieves the #KwebSourceBuffer at @index from @self. If @index is greater than
 * the highest index in the list, it will return `NULL`.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dfn-sourcebufferlist-getter)
 *
 * Returns: (transfer full) (nullable): The requested #KwebSourceBuffer or `NULL`
 * Since: 1.24
 */
KwebSourceBuffer *
kweb_source_buffer_list_index (KwebSourceBufferList * self, guint index)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self), NULL);

  GST_OBJECT_LOCK (self);
  guint length = get_length_unlocked (self);
  KwebSourceBuffer *buf = index >= length ? NULL : gst_object_ref
      (g_ptr_array_index (self->buffers, index));
  GST_OBJECT_UNLOCK (self);

  return buf;
}

/**
 * kweb_source_buffer_list_get_length:
 * @self: #KwebSourceBufferList instance
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-sourcebufferlist-length)
 *
 * Returns: The number of #KwebSourceBuffer objects in the list
 * Since: 1.24
 */
guint
kweb_source_buffer_list_get_length (KwebSourceBufferList * self)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self), 0);

  GST_OBJECT_LOCK (self);
  guint length = get_length_unlocked (self);
  GST_OBJECT_UNLOCK (self);

  return length;
}

gboolean
kweb_source_buffer_list_contains (KwebSourceBufferList * self,
    KwebSourceBuffer * buf)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self), FALSE);
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER (buf), FALSE);

  GST_OBJECT_LOCK (self);
  gboolean found = g_ptr_array_find (self->buffers, buf, NULL);
  GST_OBJECT_UNLOCK (self);

  return found;
}

void
kweb_source_buffer_list_append (KwebSourceBufferList * self,
    KwebSourceBuffer * buf)
{
  g_return_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self));

  GST_OBJECT_LOCK (self);
  g_ptr_array_add (self->buffers, gst_object_ref (buf));
  GST_OBJECT_UNLOCK (self);

  call_source_buffer_added (self);
}

gboolean
kweb_source_buffer_list_remove (KwebSourceBufferList * self,
    KwebSourceBuffer * buf)
{
  g_return_val_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self), FALSE);
  /* kweb: under the list's lock too (see kweb_source_buffer_list_remove_all). */
  gst_object_ref (buf);
  GST_OBJECT_LOCK (self);
  gboolean removed = g_ptr_array_remove (self->buffers, buf);
  GST_OBJECT_UNLOCK (self);
  gst_object_unref (buf);
  if (removed) {
    call_source_buffer_removed (self);
    return TRUE;
  } else {
    return FALSE;
  }
}

void
kweb_source_buffer_list_remove_all (KwebSourceBufferList * self)
{
  g_return_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self));
  /* kweb: emptied under its lock, as everything else here is (others look into it
   * meanwhile), and let go of without: that may be the end of a source buffer. */
  GPtrArray *none = g_ptr_array_new_with_free_func (gst_object_unref);
  GST_OBJECT_LOCK (self);
  GPtrArray *before = self->buffers;
  self->buffers = none;
  GST_OBJECT_UNLOCK (self);
  gboolean any = before->len > 0;
  g_ptr_array_unref (before);
  if (any) {
    call_source_buffer_removed (self);
  }
}

/**
 * kweb_source_buffer_list_notify_freeze:
 * @self: #KwebSourceBufferList instance
 *
 * Prevents any notifications from being emitted by @self until the next call to
 * kweb_source_buffer_list_notify_thaw().
 *
 */
void
kweb_source_buffer_list_notify_freeze (KwebSourceBufferList * self)
{
  g_return_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self));
  clear_pending_added (self);
  clear_pending_removed (self);
  set_frozen (self);
}

/**
 * kweb_source_buffer_list_notify_cancel:
 * @self: #KwebSourceBufferList instance
 *
 * Cancels any pending notifications that are waiting between calls to
 * kweb_source_buffer_list_notify_freeze() and
 * kweb_source_buffer_list_notify_thaw().
 *
 */
void
kweb_source_buffer_list_notify_cancel (KwebSourceBufferList * self)
{
  g_return_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self));
  clear_pending_added (self);
  clear_pending_removed (self);
}

/**
 * kweb_source_buffer_list_notify_added:
 * @self: #KwebSourceBufferList instance
 *
 * Explicitly notifies subscribers to the ::on-sourcebuffer-added signal that an
 * item has been added to @self.
 *
 */
void
kweb_source_buffer_list_notify_added (KwebSourceBufferList * self)
{
  g_return_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self));
  g_return_if_fail (!is_frozen (self));
  call_source_buffer_added (self);
}

/**
 * kweb_source_buffer_list_notify_removed:
 * @self: #KwebSourceBufferList instance
 *
 * Explicitly notifies subscribers to the ::on-sourcebuffer-removed signal that
 * an item has been removed from @self.
 *
 */
void
kweb_source_buffer_list_notify_removed (KwebSourceBufferList * self)
{
  g_return_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self));
  g_return_if_fail (!is_frozen (self));
  call_source_buffer_removed (self);
}

/**
 * kweb_source_buffer_list_notify_thaw:
 * @self: #KwebSourceBufferList instance
 *
 * Resumes notifications emitted from @self after a call to
 * kweb_source_buffer_list_notify_freeze(). If any notifications are pending,
 * they will be emitted as a result of this call. To prevent pending
 * notifications from being published, use
 * kweb_source_buffer_list_notify_cancel() before calling this method.
 *
 */
void
kweb_source_buffer_list_notify_thaw (KwebSourceBufferList * self)
{
  g_return_if_fail (KWEB_IS_SOURCE_BUFFER_LIST (self));
  clear_frozen (self);
  if (clear_pending_added (self)) {
    g_signal_emit (self, signals[ON_SOURCEBUFFER_ADDED], 0);
  }
  if (clear_pending_removed (self)) {
    g_signal_emit (self, signals[ON_SOURCEBUFFER_REMOVED], 0);
  }
}
