# Video & audio

Curio plays video and audio through the WebView's hardware-accelerated media engine and uses FFmpeg for thumbnails, waveforms, media metadata and cached playable copies. Both players share a transport bar with persistent volume, mute, speed and end-of-playback settings.

## Playback

Open a video or audio asset in the main stage or a separate window. Click the video frame or audio cover to play or pause, or use the bottom transport bar:

- **Play, pause and step**: Play/pause, **Previous item** and **Next item** buttons (skipping missing or offline assets).
- **Volume and mute**: Click the speaker button to toggle mute, or hover it to adjust volume (`0–100%`) with the slider or the mouse wheel. Volume and mute persist across assets and hover playback.
- **Timeline and scrubbing**: Click or drag anywhere on the seek bar to scrub, or scroll the mouse wheel over it to skip ahead (up) or back (down) by up to 5 seconds a notch. Hovering over a video timeline displays a frame preview above the timestamp. On another device a press goes to the nearest keyframe of an MP4 or MOV when one is close, so playing goes on without a long wait.
- **A–B loop handles**: On videos, drag the start and end trim handles on the timeline to loop a segment continuously.
- **Playback speed**: Choose `0.25x` to `5x` for video (`0.25x`, `0.5x`, `0.75x`, `1x`, `1.25x`, `1.5x`, `2x`, `3x`, `5x`) and `0.5x` to `2x` for audio.
- **End behavior**: Cycle the repeat button between **Repeat** (default), **Play next** and **Stop**. In a group made by hand, **Play next** goes through the group's audio and videos before the next asset. Advancing to another video starts playback even when **Autoplay** is off.
- **Fullscreen**: Click the fullscreen button, double-click the video or press ++f11++. In fullscreen video, the transport bar shows when the pointer moves within 110 px of the bottom edge or a finger taps the video. The bar and the pointer hide after 2.5 seconds without movement.
- **Orientation and frame actions**: Rotate videos in 90° steps (++r++) and mirror horizontally (++h++) on screen without changing the file. Right-clicking a video offers **Set frame as thumbnail**, **Copy this frame** (++alt+c++), **Save frame as image** (++alt+s++, hidden on read-only locations) and **Load subtitles**.

A video's thumbnail is the cover embedded in the file, as in many MP4 and MKV files (MP4 only on Android). Other videos show their first frame, which passes into the playing video without a jump. A video that starts with a blank frame, such as a fade from black, gets a frame from a moment later. Chosen thumbnails and the covers of downloaded videos stay as they are. Videos already in the library keep their thumbnail until **Refresh thumbnail**.

## Behavior

Configure playback options under **Settings › Preview › Video & audio playback**:

| Setting | Behavior |
|---|---|
| **Play on hover** | Holding the pointer still on a video or YouTube link card until the preview appears starts muted playback. Moving the pointer before then starts nothing. Resting it on an audio card shows its waveform, plays audio and seeks on click. Card mute and hover-play toggles persist app-wide. In List view, hovering a row's picture plays it the same way, without the buttons, once **Size** is at its middle or above. |
| **Scrubbing** | Shown when **Play on hover** is enabled. **Progress bar** (default) scrubs only when clicking or dragging the bottom progress bar; **Cursor** scrubs horizontally as the pointer moves across the card. |
| **Autoplay** | Starts video playback as soon as a video opens (enabled by default). |
| **Resume playback** | Continues a video where it was left (disabled by default). The position is saved on pausing, stepping away or closing the viewer, on this device only and for the last 200 videos. Stopping in the first 10 seconds or the last 3 clears it, so skimming through videos saves nothing. |

## Subtitles

The video player supports `.srt` (SubRip), `.vtt` (WebVTT), `.ass` and `.ssa` subtitles beside a video, and the text tracks inside MKV, MP4 and other videos:

- **Automatic sibling loading**: Any subtitle file beside the video with a matching filename loads when the video opens, with the first track active. A language or kind may follow the name, as in `Movie.en.srt` or `Movie.pt-BR.forced.ass`. Italic, bold and underlined text is kept. Of `.ass` files, fonts, colors and effects are left out, and signs stand about where they belong.
- **Tracks inside the video**: They are listed by language and title, and start off. Once one is chosen, the next videos start with a track in the same language until **Captions off** is chosen. This needs [FFmpeg](#ffmpeg-cache). Subtitles that are pictures, as on Blu-ray and DVD, aren't shown.
- **Switch tracks**: When subtitle tracks are loaded, click **CC** on the transport bar to switch tracks or turn captions off.
- **Load an external file**: Right-click the video and choose **Load subtitles** to pick a subtitle file. Curio loads it and copies it beside the video unless the location is read-only or a matching file already exists.

## Audio

When an audio file (`mp3`, `wav`, `flac`, `ogg`, `oga`, `opus`, `aac`, `m4a`, `aiff`, `aif`, `wma`) opens:

- **Cover art**: Curio shows embedded artwork stored in the file (with FFmpeg as fallback), or a sibling image named `cover`, `folder`, `front` or `albumart`. Otherwise it displays a music icon.
- **Waveform timeline**: FFmpeg computes and caches a peak waveform once per file. Both the player transport bar and grid hover previews use this waveform as a seek bar.
- **Audio tags and media info**: Curio's built-in audio tag reader extracts `artist`, `album`, `album_artist`, `title`, `track`, `disc`, `year`, `genre` and `composer` into searchable fields. FFmpeg supplies duration, codec, sample rate, bit rate and channels for the Inspector's **Audio** and **Video** widgets.

## FFmpeg & cache

The viewer plays media directly whenever the player supports the container and codecs: `mp4`, `mov`, `m4v`, `webm`, `mkv`, `ogg`, `mp3`, `flac`, `wav` and `aac` with H.264, H.265, VP8, VP9 or AV1. H.265, 10-bit video, `mkv` and AC-3 sound depend on the system. Each device says what its own player supports, so a phone or browser plays the original too where it can. **Settings › Plugins › Video** lists what this computer's player supports.

When an unsupported container or codec is opened or hover-played (such as `avi`, `wmv`, `flv`, `ts`, `mpg` or DTS sound), FFmpeg creates a cached MP4 copy once:

- If the player supports the video itself (such as H.265 inside `.ts`), FFmpeg remuxes it with no quality loss and converts only the sound where needed. This takes seconds.
- Otherwise, FFmpeg transcodes to H.264 and AAC using hardware acceleration when available, falling back to `libx264`.
- A video plays about a second after it is opened, while the rest is converted, and any part of it can be jumped to. Thumbnails on the timeline appear once the copy is complete.
- HDR video that is transcoded gets the colors of an ordinary screen, as do thumbnails.

Curio searches for FFmpeg in this order:

1. Custom path set for `ffmpeg` in **Settings › Plugins › Tools**.
2. `ffmpeg` and `ffprobe` in Curio's FFmpeg plugin folder (`%APPDATA%\Curio\plugins\ffmpeg` on Windows, `~/Library/Application Support/Curio/plugins/ffmpeg` on macOS, `~/.local/share/Curio/plugins/ffmpeg` on Linux) or the `CURIO_FFMPEG_DIR` environment variable.
3. The bundled FFmpeg (`resources/ffmpeg/` on Windows, `Contents/Resources/resources/ffmpeg/` on macOS).
4. The system `PATH`.
5. Package-manager install directories (WinGet, Scoop and Chocolatey on Windows; Homebrew, `/usr/bin` and `~/.local/bin` on macOS and Linux).

Verify which FFmpeg binary Curio uses on the **Video** entry in **Settings › Plugins**.

!!! note "What the bundled FFmpeg writes"
    The bundled FFmpeg reads everything FFmpeg decodes itself, but writes only H.264, FFV1, MJPEG and GIF video, AAC, MP3, Opus, FLAC, ALAC, AC-3 and WAV sound, PNG, APNG, JPEG, BMP and TIFF pictures and text subtitles. If a plugin or script needs another encoder, such as H.265, VP9, AV1, Vorbis or WebP, choose a full FFmpeg in **Settings › Plugins › Tools**.

## Codecs

- **Windows**: Curio bundles `ffmpeg.exe` and `ffprobe.exe` in `resources/ffmpeg/`, and WebView2 handles native hardware decoding. H.265 plays directly with [HEVC Video Extensions](https://apps.microsoft.com/detail/9nmzlz57r3t7) from the Microsoft Store (paid) and a graphics card that decodes it, and is converted without them.
- **macOS**: Ad-hoc signed macOS builds (macOS 12 Monterey or later, Apple Silicon and Intel) bundle `ffmpeg` and `ffprobe`, and WebKit handles native playback.
- **Linux**: Curio uses the system `ffmpeg` package for thumbnails, metadata, waveforms and playable copies, and WebKitGTK uses GStreamer for playback. If a video fails to play, install the distribution's GStreamer plugins (`gst-plugins-good`, `gst-plugins-bad`, `gst-plugins-ugly` and `gst-libav` or hardware VA-API packages).
- **Browsers on other devices**: The computer or server with the library converts what the browser can't play.
- **Android**: The app plays what the phone can play and converts nothing itself. See [Videos and HEIC photos](../libraries/android.md#videos-and-heic-photos).
- **Without FFmpeg**: Media files still index and play directly when the WebView supports their codecs, but thumbnails, durations, waveforms and cached playable copies cannot be generated. Those assets stay queued and generate thumbnails and durations automatically the next time the library is opened with FFmpeg present.
