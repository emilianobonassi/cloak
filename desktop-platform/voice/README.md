# Offline transcription for Cloak Dev T

The Linux and Windows voice pack turns a WAV, FLAC or MP3 into a timed transcript. Cloak sends the audio to the helper over a pipe. The build redirects the CLI’s standard output to the inherited pipe so a Windows console is unnecessary. The helper includes its own Whisper and ggml libraries.

## Build the optional voice pack

Use CMake 3.20+ with a C++ compiler. On Windows, use an x64 Visual Studio Developer PowerShell. From the repository root, download the public source and model once. In Windows PowerShell use `curl.exe` in place of `curl`.

```sh
git clone --depth 1 --branch v1.8.4 https://github.com/ggml-org/whisper.cpp.git out/whisper-engine
curl -fL https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin -o out/ggml-base.bin
```

The remaining commands work offline. The last one adds the helper, weights and notices to the same directory as the optional model server and Tor.

```sh
cmake -S desktop-platform/voice -B out/voice-build -DCMAKE_BUILD_TYPE=Release
cmake --build out/voice-build --config Release --target whisper-cli
cmake --install out/voice-build --config Release --prefix out/runtimes
```

Run the desktop packaging command with `--runtimes out/runtimes`. The voice model adds about 148 MB before compression.

## Sources

* [whisper.cpp v1.8.4](https://github.com/ggml-org/whisper.cpp/tree/9386f239401074690479731c1e41683fbbeac557), commit `9386f239401074690479731c1e41683fbbeac557`, includes the CLI, miniaudio and stb_vorbis. See `LICENSE-whisper.cpp`, `LICENSE-miniaudio` and `LICENSE-stb-vorbis` in the staged pack.
* [Whisper multilingual base](https://huggingface.co/ggerganov/whisper.cpp/blob/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin) uses [OpenAI’s Whisper license](https://github.com/openai/whisper/blob/8cf36f3508c9acd341a45eb2364239a3d81458b9/LICENSE), included as `LICENSE-whisper-model`. The model SHA-256 is `60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe`.
