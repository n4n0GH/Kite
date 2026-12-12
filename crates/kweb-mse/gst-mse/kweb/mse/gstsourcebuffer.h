/* GStreamer
 *
 * SPDX-License-Identifier: LGPL-2.1
 *
 * Copyright (C) 2013 Google Inc. All rights reserved.
 * Copyright (C) 2013 Orange
 * Copyright (C) 2013-2020 Apple Inc. All rights reserved.
 * Copyright (C) 2014 Sebastian Dröge <sebastian@centricular.com>
 * Copyright (C) 2015, 2016, 2017 Igalia, S.L
 * Copyright (C) 2015, 2016, 2017 Metrological Group B.V.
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

/**
 * KwebSourceBufferAppendMode:
 * @KWEB_SOURCE_BUFFER_APPEND_MODE_SEGMENTS:
 * @KWEB_SOURCE_BUFFER_APPEND_MODE_SEQUENCE:
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-appendmode)
 *
 * Since: 1.24
 */
typedef enum
{
  KWEB_SOURCE_BUFFER_APPEND_MODE_SEGMENTS,
  KWEB_SOURCE_BUFFER_APPEND_MODE_SEQUENCE,
} KwebSourceBufferAppendMode;

/**
 * KwebSourceBufferInterval:
 *
 * Since: 1.24
 */
typedef struct
{
  GstClockTime start;
  GstClockTime end;
} KwebSourceBufferInterval;

#define KWEB_TYPE_SOURCE_BUFFER (kweb_source_buffer_get_type())

KWEB_MSE_API
G_DECLARE_FINAL_TYPE (KwebSourceBuffer, kweb_source_buffer, KWEB, SOURCE_BUFFER,
    GstObject);

KWEB_MSE_API
KwebSourceBufferAppendMode kweb_source_buffer_get_append_mode (
    KwebSourceBuffer * self);

KWEB_MSE_API
gboolean kweb_source_buffer_set_append_mode (KwebSourceBuffer * self,
    KwebSourceBufferAppendMode mode, GError ** error);

KWEB_MSE_API
gchar *kweb_source_buffer_get_content_type (KwebSourceBuffer * self) G_GNUC_WARN_UNUSED_RESULT;

KWEB_MSE_API
gboolean kweb_source_buffer_get_updating (KwebSourceBuffer * self);

KWEB_MSE_API
GArray * kweb_source_buffer_get_buffered (KwebSourceBuffer * self,
                                         GError ** error) G_GNUC_WARN_UNUSED_RESULT;

KWEB_MSE_API
gboolean kweb_source_buffer_set_timestamp_offset (KwebSourceBuffer * self,
                                                 GstClockTimeDiff offset,
                                                 GError ** error);

KWEB_MSE_API
GstClockTimeDiff kweb_source_buffer_get_timestamp_offset (KwebSourceBuffer * self);

KWEB_MSE_API
gboolean kweb_source_buffer_set_append_window_start (KwebSourceBuffer * self,
                                                    GstClockTime start,
                                                    GError ** error);

KWEB_MSE_API
GstClockTime kweb_source_buffer_get_append_window_start (KwebSourceBuffer * self);

KWEB_MSE_API
gboolean kweb_source_buffer_set_append_window_end (KwebSourceBuffer * self,
                                                  GstClockTime end,
                                                  GError ** error);

KWEB_MSE_API
GstClockTime kweb_source_buffer_get_append_window_end (KwebSourceBuffer * self);

KWEB_MSE_API
gboolean kweb_source_buffer_append_buffer (KwebSourceBuffer * self,
    GstBuffer * buf, GError ** error);

KWEB_MSE_API
gboolean kweb_source_buffer_abort (KwebSourceBuffer * self, GError ** error);

KWEB_MSE_API
gboolean kweb_source_buffer_change_content_type (KwebSourceBuffer * self,
                                                const gchar * type,
                                                GError ** error);

KWEB_MSE_API
gboolean kweb_source_buffer_remove (KwebSourceBuffer * self, GstClockTime start,
                                   GstClockTime end, GError ** error);

G_END_DECLS
