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
#include "gstsourcebufferlist.h"
#include "gstsourcebuffer.h"

G_BEGIN_DECLS

KWEB_MSE_PRIVATE
KwebSourceBufferList *kweb_source_buffer_list_new (void);

KWEB_MSE_PRIVATE
gboolean kweb_source_buffer_list_contains (KwebSourceBufferList * self,
    KwebSourceBuffer * buf);

KWEB_MSE_PRIVATE
void kweb_source_buffer_list_append (KwebSourceBufferList * self,
    KwebSourceBuffer * buf);

KWEB_MSE_PRIVATE
gboolean kweb_source_buffer_list_remove (KwebSourceBufferList * self,
    KwebSourceBuffer * buf);

KWEB_MSE_PRIVATE
void kweb_source_buffer_list_remove_all (KwebSourceBufferList * self);

KWEB_MSE_PRIVATE
void kweb_source_buffer_list_notify_freeze (KwebSourceBufferList * self);

KWEB_MSE_PRIVATE
void kweb_source_buffer_list_notify_cancel (KwebSourceBufferList * self);

KWEB_MSE_PRIVATE
void kweb_source_buffer_list_notify_added (KwebSourceBufferList * self);

KWEB_MSE_PRIVATE
void kweb_source_buffer_list_notify_removed (KwebSourceBufferList * self);

KWEB_MSE_PRIVATE
void kweb_source_buffer_list_notify_thaw (KwebSourceBufferList * self);

G_END_DECLS
