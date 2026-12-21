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
#include <glib-object.h>
#include <kweb/mse/mse-prelude.h>

G_BEGIN_DECLS

#define KWEB_TYPE_MEDIA_SOURCE_TRACK_BUFFER \
    (kweb_media_source_track_buffer_get_type())

KWEB_MSE_PRIVATE
G_DECLARE_FINAL_TYPE (KwebMediaSourceTrackBuffer, kweb_media_source_track_buffer,
    KWEB, MEDIA_SOURCE_TRACK_BUFFER, GstObject);

KWEB_MSE_PRIVATE
KwebMediaSourceTrackBuffer *kweb_media_source_track_buffer_new (void);

KWEB_MSE_PRIVATE
gboolean kweb_media_source_track_buffer_is_empty (
    KwebMediaSourceTrackBuffer * self);

KWEB_MSE_PRIVATE
gint kweb_media_source_track_buffer_get_size (KwebMediaSourceTrackBuffer * self);

KWEB_MSE_PRIVATE
GstClockTime kweb_media_source_track_buffer_get_highest_end_time (
    KwebMediaSourceTrackBuffer * self);

KWEB_MSE_PRIVATE
GArray * kweb_media_source_track_buffer_get_ranges (
    KwebMediaSourceTrackBuffer * self);

KWEB_MSE_PRIVATE
void kweb_media_source_track_buffer_set_group_start (KwebMediaSourceTrackBuffer
    * self, GstClockTime group_start);

KWEB_MSE_PRIVATE
void kweb_media_source_track_buffer_process_init_segment (
    KwebMediaSourceTrackBuffer * self, gboolean sequence_mode);

KWEB_MSE_PRIVATE
void kweb_media_source_track_buffer_add (KwebMediaSourceTrackBuffer * self,
    GstSample * sample);

KWEB_MSE_PRIVATE
gsize
kweb_media_source_track_buffer_remove_range (KwebMediaSourceTrackBuffer * self,
    GstClockTime start, GstClockTime end);

KWEB_MSE_PRIVATE
void kweb_media_source_track_buffer_eos (KwebMediaSourceTrackBuffer * self);

KWEB_MSE_PRIVATE
gboolean kweb_media_source_track_buffer_is_eos (
    KwebMediaSourceTrackBuffer * self);

KWEB_MSE_PRIVATE
void kweb_media_source_track_buffer_await_new_data_until (
    KwebMediaSourceTrackBuffer * self, gint64 deadline);

KWEB_MSE_PRIVATE
void kweb_media_source_track_buffer_await_new_data_or_cancel (
    KwebMediaSourceTrackBuffer * self, gint64 deadline, const gint * cancelled);

KWEB_MSE_PRIVATE
void kweb_media_source_track_buffer_wake (KwebMediaSourceTrackBuffer * self);

KWEB_MSE_PRIVATE
gsize kweb_media_source_track_buffer_get_storage_size (
    KwebMediaSourceTrackBuffer * self);

/* kweb: another one than before: frames have come or gone. */
KWEB_MSE_PRIVATE
guint32 kweb_media_source_track_buffer_get_cookie (
    KwebMediaSourceTrackBuffer * self);

KWEB_MSE_PRIVATE
GstIterator * kweb_media_source_track_buffer_iter_samples (
    KwebMediaSourceTrackBuffer * self);

G_END_DECLS
