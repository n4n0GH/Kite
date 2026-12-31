# kweb-mse

What a page's `MediaSource` and `SourceBuffer` stand on in kweb: Media Source
Extensions, the way the players of the large video sites hand a browser their video.

A page hands over a stream piece by piece. Something has to take the pieces apart into
frames, keep the frames by their time, say which stretches of time it has, and feed a
player from them wherever it plays or seeks to. GStreamer has a library that does this,
written to the Media Source standard (`gst-libs/gst/mse` in gst-plugins-bad, since
GStreamer 1.24). This crate builds a copy of that library into kweb and gives it a small
Rust interface (`src/lib.rs`).

## Why a copy

- **The library as released does not work for what it is for.** With two source
  buffers, which every page with sound and picture apart has, it stops for ever at the
  first piece (a mutex that is not given back). GStreamer 1.28 and its development
  branch are the same in this. The other faults a real player runs into are below.
- A system may not have the library, or an older one. kweb needs GStreamer itself and
  its plugins for taking streams apart (`parsebin`, the demuxers and parsers) and for
  decoding, but not the system's Media Source library.

The copy's own names start with `Kweb` where GStreamer's start with `Gst` (types,
functions, macros), its headers are under `kweb/mse/`, and its source element answers
to `kwebmse://` and not `mse://`. So the copy and a system's own library can be loaded
into one process: GLib knows types by their names, and two libraries that both make a
`GstMediaSource` could not.

## The files

| | |
|---|---|
| `vendor.sh` | Makes `gst-mse/`: fetches the library and the AV1 parser (below) at a fixed commit, renames, generates what meson would (the enum types), applies `changes.patch`. `--check` says whether `gst-mse/` is what that gives; `--patch` writes `changes.patch` anew from `gst-mse/` |
| `gst-mse/` | The result, in git, so that a build needs neither the network nor `glib-mkenums` |
| `changes.patch` | kweb's changes to the library, against the renamed files |
| `build.rs` | Compiles `gst-mse/` into the crate. Needs GStreamer's development files (`gstreamer-1.0`, `gstreamer-base-1.0`, `gstreamer-app-1.0`, `gstreamer-codecparsers-1.0`, `gstreamer-video-1.0`, `gstreamer-pbutils-1.0`, 1.24 or later) |
| `src/pieces.rs` | Where in its stream a source buffer stands, for `abort()` |
| `src/lib.rs` | `MediaSource`, `SourceBuffer`, and what is to be known of the source element |
| `examples/msetest.rs` | The library without the engine: plays files handed over in pieces, prints what happens. `cargo run -p kweb-mse --example msetest -- 'video/webm; codecs="vp9"' v.webm 'audio/webm; codecs="opus"' a.webm 12` (the last number: where to seek to after four seconds) |

To change the library: edit `gst-mse/`, run `vendor.sh --patch`, then `vendor.sh --check`.
Each change has a comment that starts with `kweb:` and says what was wrong.

## kweb's changes

These are faults of the library, found by playing first test streams and then YouTube
through it. They are written to be sent upstream.

| What was wrong | The change | Where |
|---|---|---|
| With a second source buffer, the first initialization segment to arrive left a mutex locked, and whatever took it next waited for ever: nothing played | The mutex is given back | `gstmsesrc.c` (`update_ready_state_for_init_segment`) |
| An append was reported done ("update end") when its bytes had been handed to the library's own pipeline, before they were taken apart. A page that looks at `buffered` then, as players do, did not find what it had appended | The append is done when what was appended has gone through the pipeline and its frames are in the track buffers; a pipeline that says nothing for five seconds does not hold the buffer up | `gstappendpipeline.c` (a new callback, `end_of_append`), `gstsourcebuffer.c` (`append_to_buffer_task_func`) |
| While nothing was appended, "update" and "update end" were reported once a second: a page counted appends it had not made as done | Not reported | `gstsourcebuffer.c` (`append_to_buffer_task_func`) |
| The length a stream says it has replaced the length a page had set, whenever a stream said one | Only while the media source has no length, as the standard has it | `gstmediasource.c` (`on_duration_changed`) |
| At the end of the stream the length was left as it was | It becomes where the buffers end, as the standard has it | `gstmediasource.c` (`kweb_media_source_end_of_stream`) |
| `remove()` did nothing and reported nothing: a page that removes what it has played to make room waited for ever | The frames go (in whole groups, as the track buffers keep them), and the events of a removal follow | `gstsourcebuffer.c` (`kweb_source_buffer_remove`) |
| A source buffer took 16 MB, half a minute of video at the sizes people watch | 100 MB | `gstsourcebuffer.c` |
| Whether the playback position "has data" went by the frames one by one, and a time between two frames had none. A stream whose frames do not say how long they are (Opus in WebM; they are taken to be a sixtieth of a second) has a gap after each, the position was never in a frame, and the page was never told it can play | By the ranges the buffer says it has (`buffered`) | `gstsourcebuffer.c` (`is_within_buffered_unlocked`) |
| The position that was asked about was how far the source element had handed media on, which is ahead of playback by what the queues after it hold | Where the pipeline's sinks are | `gstmsesrc.c` (`playback_position`) |
| "Enough data" took 50 seconds ahead of the position and "future data" 5: players keep less ahead than that and were never told they could play through | 3 seconds, as in Firefox (it was 8 at first: a live stream with less in reserve never began by `autoplay`), and for "future data" what the decoder keeps back and 0.15 s more while it plays, 0.35 s more to begin, a second once it has run dry. (A second always, at first: playback began late and stood that far before the end of what there was) | `gstmsesrc.c` (`update_ready_state`, `kweb_mse_src_get_decoder_delay`) |
| After the stream had ended, its last seconds had "not enough data" wherever sound and picture did not end together | Once ended, what there is is enough | `gstmsesrc.c` (`update_ready_state`) |
| The ready state was looked at once a second | Ten times a second | `gstmsesrc.c` |
| A stream was made known to the player when its source buffer had said what is in it, each on its own. The player chose among the streams it knew of, was told of another a moment later, and now and then played on without the picture | The streams are made known together, once every source buffer has said what is in it. The tracks are asked for in the same pass that finds every source buffer ready (with sound and picture ready at the same moment on two threads, a list taken before that check had one buffer's tracks only) | `gstmsesrc.c` (`kweb_mse_src_emit_streams`) |
| The player was told "these are all the streams" for every initialization segment, also for one that brought no new stream: at a change of quality, and at the start whenever the append pipeline reported one segment twice (it does now and then, from two of its threads) | Only when a stream came | `gstmsesrc.c` (`kweb_mse_src_emit_streams`) |
| A pad's task that had an event or a buffer refused downstream paused itself, and only a seek starts a paused task again. But a refusal is also what a push into an element that is not running yet gets, and the task goes on the moment its pad is linked, which a player does before it starts what it linked the pad to. When the first frames were already waiting the task pushed at once, was refused, and the video never started: one start in five or six of a YouTube video in a Kite tab under load, none with the library's debug log on, which slows the task down | What was refused is kept and tried again a hundredth of a second later, up to ten seconds, unless it is the element itself that is flushing (a seek, shutting down) | `gstmsesrc.c` (`pad_task`) |
| The samples a pad's task took from a track's queue were never given up: every frame that was played stayed in memory | Released when pushed | `gstmsesrc.c` (`pad_task`) |
| A seek went through the element's streams without the lock that making the streams known holds. A seek that came while the streams appeared could stop no pad's task, empty the tracks under tasks that had just started, and leave those paused (found by reading the code; it is not what kept videos from starting, which was the pad's task above) | The seek holds the streams' lock from its first step to its last | `gstmsesrc.c` (`kweb_mse_src_seek`) |
| A seek held the media source's lock while it took each source buffer's; an append holds its source buffer's and asks the media source for its state. A seek while a page appended, as a player does when the quality changes, stopped both for ever, and the page with them | A seek goes through the source buffers without the media source's lock, an append asks the media source before it takes its own locks, and the media source's state is read without a lock | `gstmediasource.c` (`kweb_media_source_seek`, the getters), `gstsourcebuffer.c` (`kweb_source_buffer_append_buffer`) |
| A seek took a second for every track that had been fed all there was: the task that feeds a track slept that long before it saw that it had been cancelled | Cancelling wakes the task (`kweb_media_source_track_buffer_await_new_data_or_cancel`, `…_wake`), which waits a quarter of a second at most. (First the wait was cut to a fiftieth of a second: a track that had been fed all there was then went through all its frames fifty times a second, half a percent of a processor each) | `gstsourcebuffer.c` (`track_feed_task`, `stop_track_feed`), `gstmediasourcetrackbuffer.c` |
| A new pad's segment had its start set and nothing else (its time and position stayed 0), which is right only for a pad that starts at 0 | All of it, as a seek sets it | `gstmsesrc.c` (`kweb_mse_src_pad_new`) |
| Setting the append window's start was refused whenever it was below the end: the test was turned round, and every start was refused, 0 too. Shaka Player sets it before its first append, and nothing played (2026-12-22) | Refused when it is at or past the end, as the standard has it; kweb sets the end out of the way first, so that a window moved later is not refused against the old one | `gstsourcebuffer.c` (`kweb_source_buffer_set_append_window_start`), `src/lib.rs` (`set_append_window`) |
| `timestampOffset` was taken into account in "sequence" mode only; in "segments" mode, what pages use, it changed nothing. And it could not be negative (the library's times are unsigned): hls.js, which moves an MPEG-TS stream back by its first time (`-1.4` for ffmpeg's), had its append refused, started over, and played nothing (kaa.lt, 2026-12-12) | The offset is signed, and in "segments" mode it is added to each frame's times before the append window looks at them (the standard's coded frame processing). A frame moved before 0 is dropped, as the window would; a decode time moved below 0 is held at 0. "Sequence" mode takes it from 0 up, as before | `gstsourcebuffer.c` (`apply_timestamp_offset_unlocked`, `kweb_source_buffer_set_timestamp_offset`), `gstsourcebuffer.h` |
| A playback position before the first frame (an MPEG-TS stream through hls.js starts at 0.083 s while the element stands at 0) had no data: the ready state stayed "metadata", autoplay never began, and hls.js, which jumps such holes only while the media plays, waited for ever. It played or not by how the threads met | A position within a second of the start of all the source buffers' media, before it, counts as that start: Chromium's room for seeking to the start (`kSeekToStartFudgeRoom`) | `gstmsesrc.c` (`position_past_gap`) |
| The same anywhere else: with pictures that are not shown in the order they are decoded in, the piece "from 5 s" begins at 5.08 s, and a jump to 5 stood there for ever with all its media in (2026-12-22) | A position within a quarter of a second before media counts as its start: Firefox's room (half its `EOS_FUZZ`) | `gstmsesrc.c` (`position_past_gap`) |
| A source buffer whose media source let go of it (removed, or emptied when the media source is detached from its player) kept its feeds running: a feed holds the source buffer while it runs, and with a stream that is not ended (YouTube's are not while they play) it ran for ever, a quarter of a second at a time. The source buffer was never disposed of, which is what ends its feeds, and every video a page played kept its append pipeline, its feeds and their threads, with all that was appended, to the end of the process | Its feeds are told to end (`kweb_source_buffer_cancel_feeds`, from `empty_buffers` and `kweb_media_source_remove_source_buffer`) and are not started again; they let go of the source buffer, and whoever lets go last disposes of it | `gstsourcebuffer.c`, `gstmediasource.c` |
| The check that all source buffers had their initialization segment took the media source's list of them and never gave it back: every list, with its event queue's thread, stayed to the end of the process | Given back | `gstmsesrc.c` (`update_ready_state_for_init_segment`) |
| `parsebin` in the append pipeline answers a parser's caps question with what the decoders in the registry take. With a hardware AV1 decoder ranked first (`vaav1dec`, which takes `alignment=frame`), `av1parse` cut each temporal unit into frames, all but the first without a timestamp: the source buffer got samples it could not place, YouTube's AV1 played in jerks with GPU decoding on and a local AV1 media source stopped after its first frame | `av1parse` in the append pipeline is answered with whole temporal units (`alignment=tu`, as WebM and MP4 carry AV1, `autoplug-query`); the playback pipeline's own parser cuts them for its decoder, as for a video played directly | `gstappendpipeline.c` (`on_autoplug_query`) |
| Whoever asked what is buffered (a page's `buffered`, the source element ten times a second) had it found from every frame there is, one by one, each with the lock taken: 40 ms with an hour of a video there. A player's page asks at each picture while its controls are shown, so the pointer over an hour-long video on YouTube took a processor for itself (2026-12-21) | The ranges are kept, and follow each frame that comes; when frames are taken away they are found anew, once. A question takes 1 µs, whatever there is. `KWEB_MSE_CHECK_RANGES=1` compares what is kept with the frames at each question | `gstmediasourcetrackbuffer.c` (`ranges_append`, `ranges_insert`), `gstmediasourcesamplemap.c` |
| The task that feeds a track went through all its frames four times a second, whether new ones had come or not | Only when frames have come or gone since | `gstsourcebuffer.c` (`track_feed_task`) |
| A frame to be removed was looked for by its times, and another with the same ones taken out in its place now and then: a page that appends a stretch twice (another quality, a seek back) has two of each. The frame meant was never found again: it stayed in memory, and `buffered` went on naming it | The frame itself is taken out | `gstmediasourcesamplemap.c` (`remove_sample`) |
| After the stream had ended, a position past the end of the shorter of sound and picture had "no data": the player was stopped to wait for more, and the video never ended (H.264 with AAC 45 ms shorter) | A buffer that has ended has all it will have (`has_all_there_will_be`; the standard has its last range go on to the end of the longest) | `gstmsesrc.c` (`update_ready_state`) |
| The length of an MP4 in pieces that says none was that of its first piece (the demuxer's answer once that had gone through): a minute was two seconds long, for good, and a jump past them went to their end | Read from the header (`mvhd`, `mehd`); a header that says none gives none, not 0 | `gstappendpipeline.c` (`read_mp4_header`), `gstmediasource.c` (`on_duration_changed`) |
| `abort()` ended the append pipeline for good, so kweb did not call it, and half a segment that a page gave up stayed in the demuxer: the next one was read as its other half, a decode error (2026-12-23) | The append pipeline starts again without what it had. The tracks stay the ones they were, with their buffers and feeds. The demuxer has forgotten the header then: `src/pieces.rs` keeps it, follows where each append ends (MP4's boxes, WebM's elements), so that only a piece that was cut short makes this necessary, and puts the header before what comes next. MPEG-TS, MP3 and AAC find their way back without | `gstappendpipeline.c` (`kweb_append_pipeline_restart`), `gstsourcebuffer.c` (`kweb_source_buffer_restart_parser`) |
| An append that failed reset the append pipeline and told the media source of it, on the pipeline's own thread, with the source buffer's lock held. A page that let go of its video in that moment held the media source's lock and waited for the source buffer's: both waited for ever, and the page stood still for good, one broken file in a thousand (2026-12-26). The reset itself waits for the pipeline's threads, which take the same lock | The pipeline only says that it failed; the append's own task resets it, with no lock held (`parser_lock` is for that alone), and tells the media source after its lock is given back. A media source that is detached is closed under its lock and lets go of its source buffers without, and so does `removeSourceBuffer()` | `gstsourcebuffer.c` (`append_error`, `reset_parser_state`, `on_error`), `gstmediasource.c` (`detach`, `kweb_media_source_remove_source_buffer`), `gstappendpipeline.c` |
| A source buffer let go of its append pipeline and took that for its end. GObject holds an object while one of its signals is being answered (`pad-added`, as a header is read), so the pipeline's threads went on then, and called back into a source buffer that was freed: a crash, within a thousand videos let go of while their first piece was read (2026-12-26). The media source was handed to those callbacks without being held, too | The threads are ended, and waited for, before the source buffer goes (`kweb_append_pipeline_shutdown`); the media source is held while it is called. Whoever looks through the source buffers from such a thread, or with a lock that such a thread takes, never ends one: where theirs is the last reference, another thread gives it back (`kweb_mse_let_go`) | `gstsourcebuffer.c`, `gstappendpipeline.c`, `gstmseeventqueue.c`, `gstmsesrc.c` |
| Who stops a pad's task (a seek, a player that goes) empties the pad's track so that the task wakes, and waits for the task. But the track's feed starts with every frame that is appended, and lets the track through again: where that came between the two, the task waited for a frame and the other for the task, for ever. A player that is freed did so on the one thread that frees them, and all that a page dropped later stayed, each with its decoder, until the graphics card's memory for such things was full and its driver ended the page's process (2026-12-26) | The track is held until the task has stopped; what would let it through is remembered for afterwards (`kweb_media_source_track_hold`, `…_release`) | `gstmediasourcetrack.c`, `gstmsesrc.c` (`flush_stream`, `pad_activate_mode`) |
| Streams were made known, their pads added, on an append's thread, whatever the player was doing. A player that is let go of stops its elements, and `urisourcebin` takes for granted that a source it has stopped adds no more pads: it asserts so, which ended the page's process, and a pad that did come after pushed into queues that nobody emptied any more, so that the stop waited for ever (2026-12-26) | From the moment the element stops until it starts again, no pad is added, and the stop waits for one that is being added (`stopped`, with the streams' lock). The player is told of the streams after the lock is given back: it may answer with an event for the whole pipeline, which waits for whoever is stopping it | `gstmsesrc.c` (`kweb_mse_src_change_state`, `kweb_mse_src_emit_streams`) |
| An MP4 that went on with something that is no box was waited for: the demuxer took it for the length of a very long one | `src/pieces.rs`, which follows the boxes, notices; the buffer is marked (`GST_BUFFER_FLAG_CORRUPTED`), and the append's task takes it for one that failed | `src/lib.rs`, `gstsourcebuffer.c` (`append_to_buffer_task_func`) |
| A broken piece of picture did not end the stream while another source buffer was at an append, which is most of the time with a player: "some buffers are still updating", said to nobody | Only `endOfStream()` minds that, as the standard has it | `gstmediasource.c` (`kweb_media_source_end_of_stream`) |
| The list of source buffers was emptied, and one taken out of it, without its lock, while others looked through it with | With it | `gstsourcebufferlist.c` |
| Without a length there is never "enough" or "future data", and nothing would play. (Hidden by the fault above, which gave every MP4 stream a length, if a wrong one) | No length is no limit | `gstmsesrc.c` (`has_future_data`, `has_enough_data`) |

## What kweb adds

**Protected media** (2026-12-22): `parsebin` in the append pipeline would put a decryptor
after the demuxer of an encrypted stream (a Common Encryption MP4), where it would wait for
the page's key and hold the append up; encrypted streams are taken as they are instead
(`autoplug-select` says "expose" for elements of the "Decryptor" kind, `gstappendpipeline.c`),
and decrypted as they are played: `src/decryptor.rs`, kweb's decryptor element
(`kwebdecrypt`, registered with the AV1 parser), with the keys of `kweb-eme`.
Video that a CDM can decode goes to `kwebvideodecrypt` (`src/cdm_video.rs`, 2026-12-23), which
hands out the CDM's pictures, or decrypts as the other does where the page's keys are not a CDM's.
`examples/decrypt.rs` plays a file through it.


Not a fault of the library's, but something it has no way to do: **a media source that
outlives its pipeline.** A paused video's decoder and decoded pictures are most of what
its player takes (some 40 MB at 1080p, with Firefox's thread numbers), and kweb lets
the pipeline of a video that stands still go. A file's player fetches the file again
when it is played; a page cannot be asked to append everything a second time, and
detaching closes a media source and empties it. So:

| | |
|---|---|
| `kweb_media_source_park (source, position)` | The media source lets go of its source element and stays as it is: open or ended, its source buffers and what they hold kept, appends and removals taken as before. Asked where playback is (an append asks, to know what it may drop for room), it says where it was parked |
| `kweb_media_source_attach_again (source, element, position)` | A new source element takes the old one's place. No event, no change of state. The element starts at `position` (`kweb_mse_src_attach_at`), and once it runs it makes the streams known that the source buffers have, after telling them to feed from there (`resume_streams`, from a thread of its own, as an append's is when it tells of streams) |

`MediaSource::park` and `MediaSource::attach_again` in `src/lib.rs`; the player's side
is `Idle` in the patched servo-media-gstreamer (`player.rs`).

Another: **a pipeline that begins somewhere else.** A page knows what the media is from its
header (`loadedmetadata`, 2026-12-22; kweb reads the header itself, `kweb_eme::header`, as
the library knows the tracks only once a first frame has gone through a parser), and may jump
at once and append only what is around there. A pipeline's seek waits for its first picture,
which would be the beginning's. `kweb_mse_src_start_at (element, position)`
(`kweb_mse::start_at`) has it begin there. It must not flush: playbin blocks the pads of the
streams until it has them all, a flush waits for the threads behind them, and a page that
jumped twice in a row (a dragged slider) stopped for ever (`kwebt/earlyjump.py`). So the
tracks are moved, and each pad says so with a new segment before the first frame from there.

## The AV1 parser

`gst-mse/kweb/av1parse/` is GStreamer's `av1parse` (gst-plugins-bad, `gst/videoparsers`,
the same commit), renamed the same way: the element `kwebav1parse`, the type
`KwebAV1Parse`. GStreamer's AV1 bitstream library it stands on (`gst_av1_parser_*`, in
gstreamer-codecparsers) stays the system's. `register_parsers()` in `src/lib.rs` makes
it known when kweb starts GStreamer (the patched servo-media-gstreamer, `lib.rs`), and
takes GStreamer's own `av1parse` out of what `parsebin` picks in kweb's process:
`parsebin` keeps a parser from following itself, not another one that takes its output,
so with both ranked it plugged GStreamer's after the copy.

**Why a copy:** GStreamer's ended the program. It cuts a temporal unit into frames for a
decoder that takes frames (vaav1dec, the graphics card's), sending each frame on as it
finds it; when a part of the unit after a frame could not be parsed (damaged, or naming
what the parser has not seen), it also told its base class to skip the whole buffer. The
base class takes used or skipped bytes from one call, never both, and asserts so: Kite
1.1.2 ended on a video (2026-12-17, `gstbaseparse.c: assertion failed: (*skip == 0 ||
*flushed == 0)`, from `kwebmsesrc`'s stream). GStreamer 1.26 and 1.28 and its development
branch are the same in this; GStreamer is a system library, so the program cannot be
given a mended one but in a copy of its own.

| What was wrong | The change | Where |
|---|---|---|
| Frames of a temporal unit sent on, then the unit's rest skipped whole when a later part was damaged: the parser base's assertion ended the program | When frames of the buffer have gone out, what is left of it goes as a frame that is dropped (`kweb_av1_parse_drop_rest`), which is what skipping it would have done | `gstav1parse.c` (`kweb_av1_parse_handle_to_small_and_equal_align`) |
| (Registration) | The plugin's own registration is left out; kweb registers the element | `gstav1parse.c` |

`tests/av1parse.rs`: a clip (`tests/data/`, ffmpeg's test picture in AV1, 2.8 KB) with
the second frame of its several-frame units damaged goes through the copy to frames and
ends as streams end (through GStreamer's own it ends the test program); the intact clip
gives the same frames byte for byte as GStreamer's; players pick the copy alone.

## What is left

- A source buffer cannot change to another type (`changeType()`): the library refuses.
- A stretch that is appended again, in another quality say, stays there twice: the standard has
  the new frames take the place of those they cover, and of what is decoded from them. Both are
  fed to the decoder, by their decoding times. A page that calls `remove()` first, as most
  players do, is not concerned.
- A frame that does not say how long it is is taken to last a sixtieth of a second.
- While more may come, playback stops short of the end of what there is by what the decoder
  keeps back (H.264 0.13 to 0.23 s, VP9 and AV1 nothing) and 0.15 s; Firefox has its decoder
  give that out and plays to the last picture. A jump into that stretch goes to just before
  it (`short_of_the_edge` in the patched servo-media-gstreamer).

## Licence

The library and the AV1 parser in `gst-mse/` are GStreamer's and under the LGPL,
version 2.1 or later; their files say so. `changes.patch` is under the same. The rest of the crate is Kite's,
GPL-3.0-or-later.
