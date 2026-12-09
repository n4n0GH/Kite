/* GStreamer
 *
 * SPDX-License-Identifier: LGPL-2.1
 *
 * Copyright (C) 2013 Google Inc. All rights reserved.
 * Copyright (C) 2013 Orange
 * Copyright (C) 2013-2017 Apple Inc. All rights reserved.
 * Copyright (C) 2014 Sebastian Dröge <sebastian@centricular.com>
 * Copyright (C) 2015, 2016 Igalia, S.L
 * Copyright (C) 2015, 2016 Metrological Group B.V.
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
#include <kweb/mse/gstmsesrc.h>

#include "gstsourcebufferlist.h"

G_BEGIN_DECLS

/**
 * KwebMediaSourceReadyState:
 * @KWEB_MEDIA_SOURCE_READY_STATE_CLOSED: The #KwebMediaSource is not connected to
 * any playback element.
 * @KWEB_MEDIA_SOURCE_READY_STATE_OPEN: The #KwebMediaSource is connected to a
 * playback element and ready to append data to its #KwebSourceBuffer (s).
 * @KWEB_MEDIA_SOURCE_READY_STATE_ENDED: kweb_media_source_end_of_stream() has
 * been called on the current #KwebMediaSource
 *
 * Describes the possible states of the Media Source.
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-readystate)
 *
 * Since: 1.24
 */
typedef enum
{
  KWEB_MEDIA_SOURCE_READY_STATE_CLOSED,
  KWEB_MEDIA_SOURCE_READY_STATE_OPEN,
  KWEB_MEDIA_SOURCE_READY_STATE_ENDED,
} KwebMediaSourceReadyState;

/**
 * KwebMediaSourceError:
 * @KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE:
 * @KWEB_MEDIA_SOURCE_ERROR_TYPE:
 * @KWEB_MEDIA_SOURCE_ERROR_NOT_SUPPORTED:
 * @KWEB_MEDIA_SOURCE_ERROR_NOT_FOUND:
 * @KWEB_MEDIA_SOURCE_ERROR_QUOTA_EXCEEDED:
 *
 * Any error that can occur within #KwebMediaSource or #KwebSourceBuffer APIs.
 * These values correspond directly to those in the Web IDL specification.
 *
 * [Specification](https://webidl.spec.whatwg.org/#idl-DOMException-error-names)
 *
 * Since: 1.24
 */
typedef enum
{
  KWEB_MEDIA_SOURCE_ERROR_INVALID_STATE,
  KWEB_MEDIA_SOURCE_ERROR_TYPE,
  KWEB_MEDIA_SOURCE_ERROR_NOT_SUPPORTED,
  KWEB_MEDIA_SOURCE_ERROR_NOT_FOUND,
  KWEB_MEDIA_SOURCE_ERROR_QUOTA_EXCEEDED,
} KwebMediaSourceError;

/**
 * KwebMediaSourceEOSError:
 * @KWEB_MEDIA_SOURCE_EOS_ERROR_NONE: End the stream successfully
 * @KWEB_MEDIA_SOURCE_EOS_ERROR_NETWORK: End the stream due to a networking error
 * @KWEB_MEDIA_SOURCE_EOS_ERROR_DECODE: End the stream due to a decoding error
 *
 * Reasons for ending a #KwebMediaSource using kweb_media_source_end_of_stream().
 *
 * [Specification](https://www.w3.org/TR/media-source-2/#dom-endofstreamerror)
 *
 * Since: 1.24
 */
typedef enum
{
  KWEB_MEDIA_SOURCE_EOS_ERROR_NONE,
  KWEB_MEDIA_SOURCE_EOS_ERROR_NETWORK,
  KWEB_MEDIA_SOURCE_EOS_ERROR_DECODE,
} KwebMediaSourceEOSError;

/**
 * KwebMediaSourceRange:
 * @start: The start of this range.
 * @end: The end of this range.
 *
 * A structure describing a simplified version of the TimeRanges concept in the
 * HTML specification, only representing a single @start and @end time.
 *
 * [Specification](https://html.spec.whatwg.org/multipage/media.html#timeranges)
 *
 * Since: 1.24
 */
typedef struct
{
  GstClockTime start;
  GstClockTime end;
} KwebMediaSourceRange;

KWEB_MSE_API
gboolean kweb_media_source_is_type_supported (const gchar * type);

#define KWEB_TYPE_MEDIA_SOURCE (kweb_media_source_get_type())
#define KWEB_MEDIA_SOURCE_ERROR (kweb_media_source_error_quark())

/**
 * kweb_media_source_error_quark:
 *
 * Any error type that can be reported by the Media Source API.
 *
 * Since: 1.24
 */
KWEB_MSE_API
GQuark kweb_media_source_error_quark (void);

KWEB_MSE_API
G_DECLARE_FINAL_TYPE (KwebMediaSource, kweb_media_source, KWEB, MEDIA_SOURCE,
    GstObject);

KWEB_MSE_API
KwebMediaSource *kweb_media_source_new (void) G_GNUC_WARN_UNUSED_RESULT;

KWEB_MSE_API
void kweb_media_source_attach (KwebMediaSource * self, KwebMseSrc * element);

KWEB_MSE_API
void kweb_media_source_detach (KwebMediaSource * self);

KWEB_MSE_API
void kweb_media_source_park (KwebMediaSource * self, GstClockTime position);

KWEB_MSE_API
void kweb_media_source_attach_again (KwebMediaSource * self,
    KwebMseSrc * element, GstClockTime position);

KWEB_MSE_API
KwebSourceBufferList * kweb_media_source_get_source_buffers (
    KwebMediaSource * self) G_GNUC_WARN_UNUSED_RESULT;

KWEB_MSE_API
KwebSourceBufferList * kweb_media_source_get_active_source_buffers (
    KwebMediaSource * self) G_GNUC_WARN_UNUSED_RESULT;

KWEB_MSE_API
KwebMediaSourceReadyState kweb_media_source_get_ready_state (
    KwebMediaSource * self);

KWEB_MSE_API
GstClockTime kweb_media_source_get_position (KwebMediaSource * self);

KWEB_MSE_API
GstClockTime kweb_media_source_get_duration (KwebMediaSource * self);

KWEB_MSE_API
gboolean kweb_media_source_set_duration (KwebMediaSource * self,
                                        GstClockTime duration,
                                        GError ** error);

KWEB_MSE_API
KwebSourceBuffer * kweb_media_source_add_source_buffer (KwebMediaSource * self,
                                                      const gchar * type,
                                                      GError ** error) G_GNUC_WARN_UNUSED_RESULT;

KWEB_MSE_API
gboolean kweb_media_source_remove_source_buffer (KwebMediaSource * self,
                                                KwebSourceBuffer * buffer,
                                                GError ** error);

KWEB_MSE_API
gboolean kweb_media_source_end_of_stream (KwebMediaSource * self,
                                         KwebMediaSourceEOSError eos_error,
                                         GError ** error);

KWEB_MSE_API
gboolean kweb_media_source_set_live_seekable_range (KwebMediaSource * self,
                                                   GstClockTime start,
                                                   GstClockTime end,
                                                   GError ** error);

KWEB_MSE_API
gboolean kweb_media_source_clear_live_seekable_range (KwebMediaSource * self,
                                                     GError ** error);

KWEB_MSE_API
void kweb_media_source_get_live_seekable_range (KwebMediaSource * self,
    KwebMediaSourceRange * range);

G_END_DECLS
