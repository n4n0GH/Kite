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

#pragma once

#include <gst/gst.h>
#include <kweb/mse/mse-prelude.h>

G_BEGIN_DECLS

/**
 * KwebMseSrcReadyState:
 * @KWEB_MSE_SRC_READY_STATE_HAVE_NOTHING: No information is available about the
 * stream
 * @KWEB_MSE_SRC_READY_STATE_HAVE_METADATA: The duration is available and video
 * dimensions are available if the stream contains video
 * @KWEB_MSE_SRC_READY_STATE_HAVE_CURRENT_DATA: The current playback position can
 * be presented but future information is not available
 * @KWEB_MSE_SRC_READY_STATE_HAVE_FUTURE_DATA: There is data for the current
 * position and some amount in the future and any text tracks are ready.
 * @KWEB_MSE_SRC_READY_STATE_HAVE_ENOUGH_DATA: Either there is enough data to
 * play the stream through at the current playback and input rate or the input
 * buffer is full.
 *
 * Describes how much information a #KwebMseSrc has about the media it is playing
 * back at the current playback #KwebMseSrc:position. This type corresponds
 * directly to the ready state of a HTML Media Element and is a separate concept
 * from #KwebMediaSourceReadyState.
 *
 * [Specification](https://html.spec.whatwg.org/multipage/media.html#ready-states)
 *
 * Since: 1.24
 */
typedef enum
{
  KWEB_MSE_SRC_READY_STATE_HAVE_NOTHING,
  KWEB_MSE_SRC_READY_STATE_HAVE_METADATA,
  KWEB_MSE_SRC_READY_STATE_HAVE_CURRENT_DATA,
  KWEB_MSE_SRC_READY_STATE_HAVE_FUTURE_DATA,
  KWEB_MSE_SRC_READY_STATE_HAVE_ENOUGH_DATA,
} KwebMseSrcReadyState;

#define KWEB_TYPE_MSE_SRC (kweb_mse_src_get_type())
#define KWEB_TYPE_MSE_SRC_PAD (kweb_mse_src_pad_get_type())

KWEB_MSE_API
G_DECLARE_FINAL_TYPE (KwebMseSrc, kweb_mse_src, KWEB, MSE_SRC, GstElement);

KWEB_MSE_API
G_DECLARE_FINAL_TYPE (KwebMseSrcPad, kweb_mse_src_pad, KWEB, MSE_SRC_PAD, GstPad);

KWEB_MSE_API
GstClockTime kweb_mse_src_get_position (KwebMseSrc * self);

KWEB_MSE_API
GstClockTime kweb_mse_src_get_duration (KwebMseSrc * self);

KWEB_MSE_API
KwebMseSrcReadyState kweb_mse_src_get_ready_state (KwebMseSrc * self);

/* kweb */
KWEB_MSE_API
GstClockTime kweb_mse_src_get_decoder_delay (KwebMseSrc * self);

KWEB_MSE_API
void kweb_mse_src_start_at (KwebMseSrc * self, GstClockTime position);

KWEB_MSE_API
guint kweb_mse_src_get_n_audio (KwebMseSrc * self);

KWEB_MSE_API
guint kweb_mse_src_get_n_text (KwebMseSrc * self);

KWEB_MSE_API
guint kweb_mse_src_get_n_video (KwebMseSrc * self);

G_END_DECLS
