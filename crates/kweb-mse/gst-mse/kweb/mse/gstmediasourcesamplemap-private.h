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

#pragma once

#include <gst/gst.h>
#include <kweb/mse/mse-prelude.h>

G_BEGIN_DECLS

#define KWEB_TYPE_MEDIA_SOURCE_SAMPLE_MAP \
    (kweb_media_source_sample_map_get_type())

#define KWEB_TYPE_MEDIA_SOURCE_CODED_FRAME_GROUP \
    (kweb_media_source_coded_frame_group_get_type())

#define gst_value_get_media_source_coded_frame_group(v) \
    (KwebMediaSourceCodedFrameGroup *)(g_value_get_boxed (v))

#define gst_value_take_media_source_coded_frame_group(v, g) \
    g_value_take_boxed ((v), (g))

typedef struct {
  GstClockTime start;
  GstClockTime end;
  gsize size;
  GList *samples;
} KwebMediaSourceCodedFrameGroup;

KWEB_MSE_PRIVATE
G_DECLARE_FINAL_TYPE (KwebMediaSourceSampleMap, kweb_media_source_sample_map, KWEB,
    MEDIA_SOURCE_SAMPLE_MAP, GstObject);

KWEB_MSE_PRIVATE
KwebMediaSourceSampleMap *kweb_media_source_sample_map_new (void);

KWEB_MSE_PRIVATE
gboolean kweb_media_source_sample_map_add (KwebMediaSourceSampleMap * self,
    GstSample * sample);

KWEB_MSE_PRIVATE
void kweb_media_source_sample_map_remove (KwebMediaSourceSampleMap * self,
    GstSample * sample);

KWEB_MSE_PRIVATE
gsize kweb_media_source_sample_map_remove_range (KwebMediaSourceSampleMap * self,
    GstClockTime earliest, GstClockTime latest);

KWEB_MSE_PRIVATE
gboolean kweb_media_source_sample_map_contains (KwebMediaSourceSampleMap * self,
    GstSample * sample);

KWEB_MSE_PRIVATE
GSequenceIter * kweb_media_source_sample_map_get_begin_iter_by_pts (
    KwebMediaSourceSampleMap * self);

KWEB_MSE_PRIVATE
GstClockTime kweb_media_source_sample_map_get_highest_end_time (
    KwebMediaSourceSampleMap * self);

KWEB_MSE_PRIVATE
guint kweb_media_source_sample_map_get_size (KwebMediaSourceSampleMap * self);

KWEB_MSE_PRIVATE
gsize kweb_media_source_sample_map_get_storage_size (
    KwebMediaSourceSampleMap * self);

KWEB_MSE_PRIVATE
GstIterator *
kweb_media_source_sample_map_iter_samples_by_dts (KwebMediaSourceSampleMap * self,
    GMutex * lock, guint32 * master_cookie);

/* kweb: (the caller holds the lock the frames are changed under) */
KWEB_MSE_PRIVATE
void kweb_media_source_sample_map_foreach_by_pts (KwebMediaSourceSampleMap *
    self, GFunc func, gpointer user_data);

KWEB_MSE_PRIVATE
GType kweb_media_source_coded_frame_group_get_type (void);

KWEB_MSE_PRIVATE
KwebMediaSourceCodedFrameGroup *
kweb_media_source_coded_frame_group_copy (KwebMediaSourceCodedFrameGroup * group);

KWEB_MSE_PRIVATE
void
kweb_media_source_coded_frame_group_free (KwebMediaSourceCodedFrameGroup * group);

G_END_DECLS
