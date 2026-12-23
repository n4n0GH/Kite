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
#include "gstsourcebuffer.h"

G_BEGIN_DECLS

typedef struct
{
  void (*duration_changed) (KwebSourceBuffer * self, gpointer user_data);
  void (*received_init_segment) (KwebSourceBuffer * self, gpointer user_data);
  void (*active_state_changed) (KwebSourceBuffer * self, gpointer user_data);
} KwebSourceBufferCallbacks;

KWEB_MSE_PRIVATE
KwebSourceBuffer * kweb_source_buffer_new (const gchar * content_type,
    GstObject * parent, GError ** error);

KWEB_MSE_PRIVATE
KwebSourceBuffer * kweb_source_buffer_new_with_callbacks (
    const gchar * content_type, GstObject * parent,
    KwebSourceBufferCallbacks *callbacks, gpointer user_data, GError ** error);

KWEB_MSE_PRIVATE
void kweb_source_buffer_teardown (KwebSourceBuffer * self);

/* kweb */
gboolean kweb_source_buffer_restart_parser (KwebSourceBuffer * self,
    GError ** error);

/* kweb */
void kweb_source_buffer_cancel_feeds (KwebSourceBuffer * self);

KWEB_MSE_PRIVATE
gboolean kweb_source_buffer_has_init_segment (KwebSourceBuffer * self);

KWEB_MSE_PRIVATE
gboolean kweb_source_buffer_is_buffered (KwebSourceBuffer * self, GstClockTime
    time);

KWEB_MSE_PRIVATE
gboolean kweb_source_buffer_is_range_buffered (KwebSourceBuffer * self,
    GstClockTime start, GstClockTime end);

KWEB_MSE_PRIVATE
GstClockTime kweb_source_buffer_get_duration (KwebSourceBuffer * self);

KWEB_MSE_PRIVATE
GPtrArray * kweb_source_buffer_get_all_tracks (KwebSourceBuffer * self);

KWEB_MSE_PRIVATE
void kweb_source_buffer_seek (KwebSourceBuffer * self, GstClockTime time);

KWEB_MSE_PRIVATE
gboolean kweb_source_buffer_get_active (KwebSourceBuffer * self);

G_END_DECLS
