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

#ifdef HAVE_CONFIG_H
#include "config.h"
#endif

#include "gstmediasourcetrackbuffer-private.h"
#include "gstmediasourcesamplemap-private.h"
#include "gstmediasource.h"
#include "gstmselogging-private.h"

typedef struct
{
  gboolean enabled;
  GstClockTime group_start;
  GstClockTime group_end;
  GstClockTimeDiff offset;

  GstClockTime last_dts;
  GstClockTime last_duration;
} Timestamps;

/* kweb: what is buffered, kept as frames come (see ranges_append). */
typedef struct
{
  gboolean known;
  GArray *list;
  /* The longest frame there is, and where the last one starts. */
  GstClockTime max_duration;
  GstClockTime last_start;
} Ranges;

struct _KwebMediaSourceTrackBuffer
{
  GstObject parent_instance;

  KwebMediaSourceSampleMap *samples;
  Timestamps timestamps;
  guint eos;

  guint32 master_cookie;
  Ranges ranges;

  GCond new_data_cond;
  GMutex new_data_mutex;
};

#define g_array_new_ranges() \
  (g_array_new (TRUE, FALSE, sizeof (KwebMediaSourceRange)))

#define NEW_DATA_LOCK(a) (g_mutex_lock (&a->new_data_mutex))
#define NEW_DATA_UNLOCK(a) (g_mutex_unlock (&a->new_data_mutex))
#define NEW_DATA_SIGNAL(a) (g_cond_signal (&a->new_data_cond))
#define NEW_DATA_WAIT(a) (g_cond_wait (&a->new_data_cond, &a->new_data_mutex))
#define NEW_DATA_WAIT_UNTIL(a, d) \
    (g_cond_wait_until (&a->new_data_cond, &a->new_data_mutex, d))

static void timestamps_init (Timestamps * self, gboolean enabled);
static void timestamps_process (Timestamps * self, GstSample * sample);
static void ranges_follow_unlocked (KwebMediaSourceTrackBuffer * self,
    GstSample * sample);

G_DEFINE_TYPE (KwebMediaSourceTrackBuffer, kweb_media_source_track_buffer,
    GST_TYPE_OBJECT);

static void
invalidate_cookie (KwebMediaSourceTrackBuffer * self)
{
  self->master_cookie++;
}

KwebMediaSourceTrackBuffer *
kweb_media_source_track_buffer_new (void)
{
  return gst_object_ref_sink (g_object_new (KWEB_TYPE_MEDIA_SOURCE_TRACK_BUFFER,
          NULL));
}

static void
kweb_media_source_track_buffer_finalize (GObject * object)
{
  KwebMediaSourceTrackBuffer *self = KWEB_MEDIA_SOURCE_TRACK_BUFFER (object);
  gst_object_unref (self->samples);
  g_array_unref (self->ranges.list);
  g_cond_clear (&self->new_data_cond);
  g_mutex_clear (&self->new_data_mutex);
  G_OBJECT_CLASS (kweb_media_source_track_buffer_parent_class)->finalize
      (object);
}

static void
kweb_media_source_track_buffer_class_init (KwebMediaSourceTrackBufferClass *
    klass)
{
  GObjectClass *oclass = G_OBJECT_CLASS (klass);

  oclass->finalize = GST_DEBUG_FUNCPTR (kweb_media_source_track_buffer_finalize);
}

static void
kweb_media_source_track_buffer_init (KwebMediaSourceTrackBuffer * self)
{
  self->samples = kweb_media_source_sample_map_new ();
  self->eos = FALSE;
  self->master_cookie = 0;
  self->ranges.list = g_array_new_ranges ();
  self->ranges.known = TRUE;
  timestamps_init (&self->timestamps, FALSE);
  g_cond_init (&self->new_data_cond);
  g_mutex_init (&self->new_data_mutex);
}

void
kweb_media_source_track_buffer_process_init_segment (KwebMediaSourceTrackBuffer
    * self, gboolean sequence_mode)
{
  NEW_DATA_LOCK (self);

  timestamps_init (&self->timestamps, sequence_mode);

  NEW_DATA_UNLOCK (self);
}

void
kweb_media_source_track_buffer_set_group_start (KwebMediaSourceTrackBuffer
    * self, GstClockTime group_start)
{
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE_TRACK_BUFFER (self));
  if (self->timestamps.enabled) {
    self->timestamps.group_start = group_start;
  }
}

void
kweb_media_source_track_buffer_add (KwebMediaSourceTrackBuffer * self,
    GstSample * sample)
{
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE_TRACK_BUFFER (self));
  g_return_if_fail (GST_IS_SAMPLE (sample));

  NEW_DATA_LOCK (self);

  timestamps_process (&self->timestamps, sample);
  if (kweb_media_source_sample_map_add (self->samples, sample)) {
    ranges_follow_unlocked (self, sample);
    invalidate_cookie (self);
  }

  NEW_DATA_SIGNAL (self);
  NEW_DATA_UNLOCK (self);
}

gsize
kweb_media_source_track_buffer_remove_range (KwebMediaSourceTrackBuffer * self,
    GstClockTime earliest, GstClockTime latest)
{
  NEW_DATA_LOCK (self);
  guint before = kweb_media_source_sample_map_get_size (self->samples);
  gsize size = kweb_media_source_sample_map_remove_range (self->samples,
      earliest, latest);
  if (kweb_media_source_sample_map_get_size (self->samples) != before) {
    self->ranges.known = FALSE;
    invalidate_cookie (self);
  }
  NEW_DATA_SIGNAL (self);
  NEW_DATA_UNLOCK (self);
  return size;
}

static gboolean
is_eos (KwebMediaSourceTrackBuffer * self)
{
  return g_atomic_int_get (&self->eos);
}

void
kweb_media_source_track_buffer_eos (KwebMediaSourceTrackBuffer * self)
{
  g_return_if_fail (KWEB_IS_MEDIA_SOURCE_TRACK_BUFFER (self));
  NEW_DATA_LOCK (self);
  g_atomic_int_set (&self->eos, TRUE);
  NEW_DATA_SIGNAL (self);
  NEW_DATA_UNLOCK (self);
}

gboolean
kweb_media_source_track_buffer_is_eos (KwebMediaSourceTrackBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE_TRACK_BUFFER (self), FALSE);
  return is_eos (self);
}

void
kweb_media_source_track_buffer_await_new_data_until (KwebMediaSourceTrackBuffer *
    self, gint64 deadline)
{
  NEW_DATA_LOCK (self);
  NEW_DATA_WAIT_UNTIL (self, deadline);
  NEW_DATA_UNLOCK (self);
}

/* kweb: the same, but not at all once *cancelled is set, and
 * kweb_media_source_track_buffer_wake() ends it: so that whoever waits can wait
 * long and still be stopped at once. (The flag is looked at with the lock held that
 * the waker takes: set before, it is seen; set after, the waker's signal comes
 * while this waits.) */
void
kweb_media_source_track_buffer_await_new_data_or_cancel (KwebMediaSourceTrackBuffer
    * self, gint64 deadline, const gint * cancelled)
{
  NEW_DATA_LOCK (self);
  if (!g_atomic_int_get (cancelled)) {
    NEW_DATA_WAIT_UNTIL (self, deadline);
  }
  NEW_DATA_UNLOCK (self);
}

void
kweb_media_source_track_buffer_wake (KwebMediaSourceTrackBuffer * self)
{
  NEW_DATA_LOCK (self);
  NEW_DATA_SIGNAL (self);
  NEW_DATA_UNLOCK (self);
}

gint
kweb_media_source_track_buffer_get_size (KwebMediaSourceTrackBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE_TRACK_BUFFER (self), 0);
  return kweb_media_source_sample_map_get_size (self->samples);
}

GstClockTime
kweb_media_source_track_buffer_get_highest_end_time (KwebMediaSourceTrackBuffer
    * self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE_TRACK_BUFFER (self),
      GST_CLOCK_TIME_NONE);
  return kweb_media_source_sample_map_get_highest_end_time (self->samples);
}

/* kweb: the ranges were found anew from the first frame to the last whenever somebody
 * asked: a player's page does at each picture while its controls are shown, and the source
 * element ten times a second. With an hour of a video there (a mix of music, low in bits,
 * fits whole) that was 40 ms a question: hovering over the video took a processor for itself
 * (YouTube, 2026-12-21). They are kept now, and follow each frame that comes; only when
 * frames are taken away are they found anew, once. (They are the same as before, but for a
 * frame that ends before the one it follows, which does not make its range end earlier.) */

/* What is taken for one range, whatever the length of its frames. */
#define SMALLEST_GAP (GST_SECOND / 10)

static inline GstClockTime
gap_tolerance (Ranges * self)
{
  return MAX (SMALLEST_GAP, self->max_duration * 2);
}

/* The next frame by presentation time, after all there are. */
static void
ranges_append (Ranges * self, GstClockTime start, GstClockTime duration)
{
  GstClockTime end = start + duration;

  self->max_duration = MAX (self->max_duration, duration);
  if (self->list->len > 0) {
    KwebMediaSourceRange *last = &g_array_index (self->list,
        KwebMediaSourceRange, self->list->len - 1);
    if (last->end == 0 || start <= last->end + gap_tolerance (self)) {
      last->end = MAX (last->end, end);
      return;
    }
  }
  KwebMediaSourceRange range = {.start = start,.end = end };
  g_array_append_val (self->list, range);
}

/* A frame that comes before others there are (those of a stream whose frames are decoded in
 * another order than they are shown, or what a page fills a hole with). FALSE if the ranges
 * have to be found anew: how small a gap is no gap goes by the longest frame before it, and
 * only if none is long enough to count is it the same everywhere. */
static gboolean
ranges_insert (Ranges * self, GstClockTime start, GstClockTime duration)
{
  GstClockTime end = start + duration;
  GArray *list = self->list;

  if (list->len > 0) {
    KwebMediaSourceRange *last =
        &g_array_index (list, KwebMediaSourceRange, list->len - 1);
    if (start >= last->start && end <= last->end) {
      self->max_duration = MAX (self->max_duration, duration);
      return TRUE;
    }
  }
  self->max_duration = MAX (self->max_duration, duration);
  if (gap_tolerance (self) > SMALLEST_GAP) {
    return FALSE;
  }

  /* The first range it touches, and with it all it joins. */
  guint at = 0;
  while (at < list->len && g_array_index (list, KwebMediaSourceRange,
          at).end + SMALLEST_GAP < start) {
    at++;
  }
  KwebMediaSourceRange joined = {.start = start,.end = end };
  guint n = 0;
  while (at + n < list->len) {
    KwebMediaSourceRange *range =
        &g_array_index (list, KwebMediaSourceRange, at + n);
    if (range->start > joined.end + SMALLEST_GAP) {
      break;
    }
    joined.start = MIN (joined.start, range->start);
    joined.end = MAX (joined.end, range->end);
    n++;
  }
  if (n > 0) {
    g_array_index (list, KwebMediaSourceRange, at) = joined;
    if (n > 1) {
      g_array_remove_range (list, at + 1, n - 1);
    }
  } else {
    g_array_insert_val (list, at, joined);
  }
  return TRUE;
}

static void
ranges_append_sample (GstSample * sample, Ranges * self)
{
  GstBuffer *buffer = gst_sample_get_buffer (sample);
  ranges_append (self, GST_BUFFER_PTS (buffer), GST_BUFFER_DURATION (buffer));
  self->last_start = GST_BUFFER_PTS (buffer);
}

static void
ranges_find_anew_unlocked (KwebMediaSourceTrackBuffer * self, Ranges * ranges)
{
  g_array_set_size (ranges->list, 0);
  ranges->max_duration = 0;
  ranges->last_start = 0;
  kweb_media_source_sample_map_foreach_by_pts (self->samples,
      (GFunc) ranges_append_sample, ranges);
  ranges->known = TRUE;
}

/* For tests (KWEB_MSE_CHECK_RANGES=1): what was kept is what all the frames say. */
static void
ranges_check_unlocked (KwebMediaSourceTrackBuffer * self)
{
  static gsize looked = 0;
  static gboolean check = FALSE;
  if (g_once_init_enter (&looked)) {
    check = g_getenv ("KWEB_MSE_CHECK_RANGES") != NULL;
    g_once_init_leave (&looked, 1);
  }
  if (!check) {
    return;
  }
  Ranges anew = {.list = g_array_new_ranges () };
  ranges_find_anew_unlocked (self, &anew);
  GArray *kept = self->ranges.list;
  gboolean same = kept->len == anew.list->len
      && self->ranges.max_duration == anew.max_duration
      && self->ranges.last_start == anew.last_start
      && (kept->len == 0 || memcmp (kept->data, anew.list->data,
          kept->len * sizeof (KwebMediaSourceRange)) == 0);
  g_printerr ("kweb-mse: %s: %u kept, %u by the frames\n",
      same ? "ranges checked" : "ranges differ", kept->len, anew.list->len);
  g_array_unref (anew.list);
}

static void
ranges_follow_unlocked (KwebMediaSourceTrackBuffer * self, GstSample * sample)
{
  Ranges *ranges = &self->ranges;
  if (!ranges->known) {
    return;
  }
  GstBuffer *buffer = gst_sample_get_buffer (sample);
  if (GST_BUFFER_PTS (buffer) >= ranges->last_start) {
    ranges_append_sample (sample, ranges);
  } else {
    ranges->known = ranges_insert (ranges, GST_BUFFER_PTS (buffer),
        GST_BUFFER_DURATION (buffer));
  }
}

GArray *
kweb_media_source_track_buffer_get_ranges (KwebMediaSourceTrackBuffer * self)
{
  GArray *copy = g_array_new_ranges ();

  NEW_DATA_LOCK (self);
  if (!self->ranges.known) {
    ranges_find_anew_unlocked (self, &self->ranges);
  } else {
    ranges_check_unlocked (self);
  }
  GArray *list = self->ranges.list;
  /* (Nothing but a frame of no length at 0 is no range.) */
  if (list->len > 0 && g_array_index (list, KwebMediaSourceRange,
          list->len - 1).end > 0) {
    g_array_append_vals (copy, list->data, list->len);
  }
  NEW_DATA_UNLOCK (self);

  return copy;
}

static void
timestamps_init (Timestamps * self, gboolean enabled)
{
  self->enabled = enabled;
  self->group_start = GST_CLOCK_TIME_NONE;
  self->group_end = GST_CLOCK_TIME_NONE;
  self->offset = 0;
  self->last_dts = 0;
  self->last_duration = 0;
}

static void
timestamps_process (Timestamps * self, GstSample * sample)
{
  if (!self->enabled) {
    return;
  }

  GstBuffer *buffer = gst_sample_get_buffer (sample);
  GstClockTime duration = GST_BUFFER_DURATION (buffer);

  GstClockTime pts = 0;
  GstClockTime dts = 0;

  if (GST_CLOCK_TIME_IS_VALID (self->group_start)) {
    self->offset = self->group_start - pts;
    self->group_end = self->group_start;
    self->group_start = GST_CLOCK_TIME_NONE;
  }

  if (self->offset != 0) {
    pts += self->offset;
    dts += self->offset;
  }

  GstClockTime end_pts = pts + duration;

  self->last_dts = dts;
  self->last_duration = duration;

  if (GST_CLOCK_TIME_IS_VALID (self->group_end)) {
    self->group_end = MAX (self->group_end, end_pts);
  }
  self->offset = end_pts;

  GST_BUFFER_PTS (buffer) = pts;
  GST_BUFFER_DTS (buffer) = dts;
}

gsize
kweb_media_source_track_buffer_get_storage_size (KwebMediaSourceTrackBuffer *
    self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE_TRACK_BUFFER (self), 0);
  return kweb_media_source_sample_map_get_storage_size (self->samples);
}

guint32
kweb_media_source_track_buffer_get_cookie (KwebMediaSourceTrackBuffer * self)
{
  g_return_val_if_fail (KWEB_IS_MEDIA_SOURCE_TRACK_BUFFER (self), 0);
  NEW_DATA_LOCK (self);
  guint32 cookie = self->master_cookie;
  NEW_DATA_UNLOCK (self);
  return cookie;
}

GstIterator *
kweb_media_source_track_buffer_iter_samples (KwebMediaSourceTrackBuffer * self)
{
  return kweb_media_source_sample_map_iter_samples_by_dts (self->samples,
      &self->new_data_mutex, &self->master_cookie);
}
