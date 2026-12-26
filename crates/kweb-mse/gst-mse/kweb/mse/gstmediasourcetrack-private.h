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

typedef enum
{
  KWEB_MEDIA_SOURCE_TRACK_TYPE_AUDIO,
  KWEB_MEDIA_SOURCE_TRACK_TYPE_VIDEO,
  KWEB_MEDIA_SOURCE_TRACK_TYPE_TEXT,
  KWEB_MEDIA_SOURCE_TRACK_TYPE_OTHER,
} KwebMediaSourceTrackType;

#define KWEB_TYPE_MEDIA_SOURCE_TRACK (kweb_media_source_track_get_type())

KWEB_MSE_PRIVATE
G_DECLARE_FINAL_TYPE (KwebMediaSourceTrack, kweb_media_source_track, KWEB,
    MEDIA_SOURCE_TRACK, GstObject);

KWEB_MSE_PRIVATE
KwebMediaSourceTrackType kweb_media_source_track_get_track_type (
    KwebMediaSourceTrack * self);

KWEB_MSE_PRIVATE
const gchar *
kweb_media_source_track_get_id (KwebMediaSourceTrack * self);

KWEB_MSE_PRIVATE
gboolean kweb_media_source_track_get_active (KwebMediaSourceTrack * self);

KWEB_MSE_PRIVATE
KwebMediaSourceTrack *kweb_media_source_track_new (KwebMediaSourceTrackType type,
    const gchar * track_id);

KWEB_MSE_PRIVATE
KwebMediaSourceTrack *
kweb_media_source_track_new_with_initial_caps (KwebMediaSourceTrackType type,
    const gchar * track_id, GstCaps * initial_caps);

KWEB_MSE_PRIVATE
KwebMediaSourceTrack * kweb_media_source_track_new_with_size (
    KwebMediaSourceTrackType type, const gchar * track_id, gsize size);

KWEB_MSE_PRIVATE
GstCaps *kweb_media_source_track_get_initial_caps (KwebMediaSourceTrack * self);

KWEB_MSE_PRIVATE
GstStreamType
kweb_media_source_track_get_stream_type (KwebMediaSourceTrack * self);

KWEB_MSE_API
void kweb_media_source_track_set_active (KwebMediaSourceTrack * self,
    gboolean active);

KWEB_MSE_PRIVATE
GstMiniObject *kweb_media_source_track_pop (KwebMediaSourceTrack * self);

KWEB_MSE_PRIVATE
gboolean kweb_media_source_track_push (KwebMediaSourceTrack * self,
    GstSample * sample);

KWEB_MSE_PRIVATE
gboolean kweb_media_source_track_push_eos (KwebMediaSourceTrack * self);

KWEB_MSE_PRIVATE
void kweb_media_source_track_flush (KwebMediaSourceTrack * self);

KWEB_MSE_PRIVATE
void kweb_media_source_track_resume (KwebMediaSourceTrack * self);

/* kweb */
KWEB_MSE_PRIVATE
void kweb_media_source_track_hold (KwebMediaSourceTrack * self);

KWEB_MSE_PRIVATE
void kweb_media_source_track_release (KwebMediaSourceTrack * self);

KWEB_MSE_PRIVATE
gboolean kweb_media_source_track_is_empty (KwebMediaSourceTrack * self);

KWEB_MSE_PRIVATE
GstStreamType kweb_media_source_track_type_to_stream_type (
    KwebMediaSourceTrackType type);

KWEB_MSE_PRIVATE
KwebMediaSourceTrackType kweb_media_source_track_type_from_stream_type (
    GstStreamType type);

G_END_DECLS
