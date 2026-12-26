/* GStreamer
 *
 * SPDX-License-Identifier: LGPL-2.1
 *
 * Copyright (C) 2023 Collabora Ltd.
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

#include <gst/base/gstdataqueue.h>
#include <kweb/mse/mse-prelude.h>

#include "gstmseeventqueue-private.h"

struct _KwebMseEventQueue
{
  GstObject parent_instance;

  KwebMseEventQueueCallback callback;
  gpointer user_data;

  GstTask *task;
  /* kweb: the task's lock is the task's own (see kweb_mse_event_queue_init). */
  GstDataQueue *queue;
};

G_DEFINE_TYPE (KwebMseEventQueue, kweb_mse_event_queue, GST_TYPE_OBJECT);

KwebMseEventQueue *
kweb_mse_event_queue_new (KwebMseEventQueueCallback callback, gpointer user_data)
{
  g_return_val_if_fail (callback != NULL, NULL);

  KwebMseEventQueue *self = g_object_new (KWEB_TYPE_MSE_EVENT_QUEUE, NULL);

  self->callback = callback;
  self->user_data = user_data;

  gst_task_start (self->task);

  return g_object_ref_sink (self);
}

static void
kweb_mse_background_event_queue_dispose (GObject * obj)
{
  KwebMseEventQueue *self = KWEB_MSE_EVENT_QUEUE (obj);

  gst_data_queue_set_flushing (self->queue, TRUE);
  gst_data_queue_flush (self->queue);

  G_OBJECT_CLASS (kweb_mse_event_queue_parent_class)->dispose (obj);
}

static void
kweb_mse_background_event_queue_finalize (GObject * obj)
{
  KwebMseEventQueue *self = KWEB_MSE_EVENT_QUEUE (obj);

  /* kweb: the last to hold the queue can be its own task's thread: what it tells of
   * an event (a signal's emission) holds the queue's owner for that time, and the
   * owner is disposed of there when everyone else has let go meanwhile. That thread
   * cannot wait for itself (GstTask warns and does not stop the task); it is told to
   * stop, and leaves when the callback it is in returns. */
  gst_task_stop (self->task);
  if (self->task->thread != g_thread_self ()) {
    gst_task_join (self->task);
  }
  gst_clear_object (&self->task);
  gst_clear_object (&self->queue);

  G_OBJECT_CLASS (kweb_mse_event_queue_parent_class)->finalize (obj);
}

void
kweb_mse_event_queue_class_init (KwebMseEventQueueClass * klass)
{
  GObjectClass *oclass = G_OBJECT_CLASS (klass);

  oclass->dispose = GST_DEBUG_FUNCPTR (kweb_mse_background_event_queue_dispose);
  oclass->finalize =
      GST_DEBUG_FUNCPTR (kweb_mse_background_event_queue_finalize);
}

static void
task_func (KwebMseEventQueue * self)
{
  GstTask *task = self->task;
  GstDataQueue *queue = self->queue;
  GstDataQueueItem *item = NULL;
  if (!gst_data_queue_pop (queue, &item)) {
    gst_task_stop (task);
    return;
  }
  self->callback (item, self->user_data);
  if (item->destroy) {
    item->destroy (item);
  }
}

static gboolean
never_full (GstDataQueue * queue, guint visible, guint bytes, guint64 time,
    gpointer user_data)
{
  return FALSE;
}

static void
free_task_lock (GRecMutex * lock)
{
  g_rec_mutex_clear (lock);
  g_free (lock);
}

void
kweb_mse_event_queue_init (KwebMseEventQueue * self)
{
  self->queue = gst_data_queue_new (never_full, NULL, NULL, NULL);
  self->task = gst_task_new ((GstTaskFunction) task_func, self, NULL);
  /* kweb: the lock was a part of this object and was freed with it, while the task's
   * thread, which may be the one that frees the object (see finalize), still had to
   * unlock it. It is the task's now and is freed with the task, which that thread
   * holds until it is done. */
  GRecMutex *lock = g_new0 (GRecMutex, 1);
  g_rec_mutex_init (lock);
  gst_task_set_lock (self->task, lock);
  g_object_set_data_full (G_OBJECT (self->task), "kweb-task-lock", lock,
      (GDestroyNotify) free_task_lock);
}

gboolean
kweb_mse_event_queue_push (KwebMseEventQueue * self, GstDataQueueItem * item)
{
  g_return_val_if_fail (KWEB_IS_MSE_EVENT_QUEUE (self), FALSE);
  g_return_val_if_fail (item != NULL, FALSE);
  return gst_data_queue_push (self->queue, item);
}

static void
let_go_now (gpointer object, G_GNUC_UNUSED gpointer user_data)
{
  g_object_unref (object);
}

/* kweb: gives back a reference to a source buffer (or what may be the last to hold one)
 * without being the one that ends it. The end of a source buffer waits for the threads
 * of its append pipeline, and those take the locks of the media source and of the source
 * element: so it must not come on such a thread, nor with such a lock held. Both looked
 * through the media source's source buffers, holding each for a moment, and were the last
 * to hold it when a page let go of its video in that moment. Where this is the last
 * reference, a thread of its own gives it back. (No more than g_object_unref does itself
 * while there are others; nothing here has toggle references.) */
void
kweb_mse_let_go (gpointer object)
{
  g_return_if_fail (G_IS_OBJECT (object));
  gint *count = (gint *) & G_OBJECT (object)->ref_count;
  for (gint before = g_atomic_int_get (count); before > 1;
      before = g_atomic_int_get (count)) {
    if (g_atomic_int_compare_and_exchange (count, before, before - 1)) {
      return;
    }
  }
  static gsize pool = 0;
  if (g_once_init_enter (&pool)) {
    g_once_init_leave (&pool, (gsize) g_thread_pool_new (let_go_now, NULL, 1,
            FALSE, NULL));
  }
  g_thread_pool_push ((GThreadPool *) pool, object, NULL);
}
