/* GStreamer
 *
 * SPDX-License-Identifier: LGPL-2.1
 *
 * Copyright (C) 2016, 2017 Metrological Group B.V.
 * Copyright (C) 2016, 2017 Igalia S.L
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
#include <kweb/mse/gstmediasourcetrack-private.h>

G_BEGIN_DECLS

#define KWEB_TYPE_APPEND_PIPELINE (kweb_append_pipeline_get_type())

KWEB_MSE_PRIVATE
G_DECLARE_FINAL_TYPE (KwebAppendPipeline, kweb_append_pipeline, KWEB,
  APPEND_PIPELINE, GstObject);

typedef struct
{
  void (*received_init_segment) (KwebAppendPipeline   * self,
                                 gpointer              user_data);
  void (*duration_changed)      (KwebAppendPipeline   * self,
                                 gpointer              user_data);
  void (*new_sample)            (KwebAppendPipeline   * self,
                                 KwebMediaSourceTrack * track,
                                 GstSample           * sample,
                                 gpointer              user_data);
  void (*eos)                   (KwebAppendPipeline   * self,
                                 KwebMediaSourceTrack * track,
                                 gpointer              user_data);
  void (*error)                 (KwebAppendPipeline   * self,
                                 gpointer              user_data);
  /* kweb: what was appended last has gone through the pipeline, and its frames
   * were handed over (new_sample). */
  void (*end_of_append)         (KwebAppendPipeline   * self,
                                 gpointer              user_data);
} KwebAppendPipelineCallbacks;

KWEB_MSE_PRIVATE
KwebAppendPipeline * kweb_append_pipeline_new (
    KwebAppendPipelineCallbacks * callbacks, gpointer user_data,
    GError ** error);

KWEB_MSE_PRIVATE
GstFlowReturn kweb_append_pipeline_append (KwebAppendPipeline * self,
    GstBuffer * buffer);

KWEB_MSE_PRIVATE
GstFlowReturn kweb_append_pipeline_eos (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
gboolean kweb_append_pipeline_stop (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
gboolean kweb_append_pipeline_reset (KwebAppendPipeline * self);

/* kweb */
KWEB_MSE_PRIVATE
gboolean kweb_append_pipeline_restart (KwebAppendPipeline * self);

/* kweb */
KWEB_MSE_PRIVATE
void kweb_append_pipeline_shutdown (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
gsize kweb_append_pipeline_n_tracks (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
gboolean kweb_append_pipeline_has_init_segment (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
GstClockTime kweb_append_pipeline_get_duration (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
GPtrArray *kweb_append_pipeline_get_audio_tracks (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
GPtrArray *kweb_append_pipeline_get_text_tracks (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
GPtrArray *kweb_append_pipeline_get_video_tracks (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
gboolean kweb_append_pipeline_get_eos (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
void kweb_append_pipeline_fail (KwebAppendPipeline * self);

KWEB_MSE_PRIVATE
gboolean kweb_append_pipeline_get_failed (KwebAppendPipeline * self);

G_END_DECLS
