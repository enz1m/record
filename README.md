# Record

Take photos, record webcam video and save voice memos. Pause a take or discard it before saving.

[Record guide](https://enzim.dev/docs/apps/record)

<table>
  <tr>
    <td align="center"><a href="docs/screenshots/window-light.png"><img src="docs/screenshots/window-light.png" width="390" alt="Record recording a voice note, light"></a><br><sub>Light</sub></td>
    <td align="center"><a href="docs/screenshots/window-dark.png"><img src="docs/screenshots/window-dark.png" width="390" alt="Record recording a voice note, dark"></a><br><sub>Dark</sub></td>
  </tr>
</table>

Click a screenshot to enlarge. The screenshots show example data.

## Install

With the [enzim Apps remote](https://flatpak.enzim.dev/) configured, run `flatpak install enzim dev.enzim.Record`.

## Privacy and permissions

Camera and microphone input starts only on request. Record saves media in Record subfolders of Pictures, Videos and Music. Optional transcription sends a saved voice take to the local enzimOS AI service after confirmation. No network access is required.

Video starts silent. Enable the microphone before recording if you want sound. Pausing keeps inputs open. Stop or discard to release them. Camera access uses the desktop camera portal and PipeWire. The Flatpak uses WebM and PulseAudio. The app opens only the selected camera and does not capture the screen. The native build can also use ALSA and H.264 with a suitable FFmpeg build. Transcription uses the resident Voice Typing speech service when available, with the desktop AI transcription service as fallback. It accepts voice takes up to one minute and does not open the microphone while transcribing a saved take.

## Build and run

Install Rust through rustup, a C compiler, pkg-config, Wayland development libraries, libxkbcommon, PipeWire and SPA development libraries and fonts. Install FFmpeg and ffprobe with PulseAudio, VP8, Opus and H.264 support.

```sh
cargo run --locked
cargo run --locked -- --check
```

See [Contributing](CONTRIBUTING.md) for checks and [the changelog](CHANGELOG.md) for releases.

## Community

Questions, ideas or something to show? Join the [enzimOS forum](https://forum.enzim.dev).

## License

[MIT](LICENSE)
