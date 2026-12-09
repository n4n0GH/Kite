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

#include <glib.h>
#include <gst/gst.h>
#include "gstmsesrc.h"
#include "gstmediasource.h"
#include "gstmediasourcetrack-private.h"

G_BEGIN_DECLS

KWEB_MSE_PRIVATE
void kweb_mse_src_set_duration (KwebMseSrc * self, GstClockTime duration);

KWEB_MSE_PRIVATE
void kweb_mse_src_network_error (KwebMseSrc * self);

KWEB_MSE_PRIVATE
void kweb_mse_src_decode_error (KwebMseSrc * self);

KWEB_MSE_PRIVATE
void kweb_mse_src_emit_streams (KwebMseSrc * self, KwebMediaSourceTrack ** tracks,
    gsize n_tracks);

KWEB_MSE_PRIVATE
void kweb_mse_src_attach (KwebMseSrc * self, KwebMediaSource * media_source);

KWEB_MSE_PRIVATE
void kweb_mse_src_attach_at (KwebMseSrc * self, KwebMediaSource * media_source,
    GstClockTime position);

KWEB_MSE_PRIVATE
void kweb_mse_src_detach (KwebMseSrc * self);

G_END_DECLS
