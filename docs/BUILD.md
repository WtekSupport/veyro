# Veyro — Сборка

English summary: [BUILD.en.md](BUILD.en.md).

## Философия

**Любая стандартная сборка включает весь доступный локальный функционал:**

- локальный Whisper (распознавание речи);
- локальный LLM (режим «Оптимизация (ИИ)» и custom skills);
- GPU-ускорение — **автоматически**, если на машине есть Vulkan SDK (Windows/Linux), Metal (macOS) или CUDA (опционально).

Скрипты `npm run tauri:dev` и `npm run tauri:build` на Windows **не требуют** ручного выбора `--features`.  
Переменные окружения нужны только чтобы **отключить** части стека, а не чтобы «включить» базовые возможности.

| Команда (Windows) | Что собирается |
|-------------------|----------------|
| `npm run tauri:dev` | dev + полный локальный стек + лучший GPU backend |
| `npm run tauri:build` | release + NSIS + полный локальный стек + GPU |

Облачный режим (только OpenAI, без whisper.cpp / llama.cpp) — **исключение** для CI или отладки, когда локальные компоненты явно отключены (см. ниже).

### Версионирование

Каждая сборка (dev и prod) увеличивает номер билда: `1.7.98` → `1.7.99` → `1.8.0`.  
Билд: `0…99`, при переполнении +1 к minor, билд сбрасывается в `0`.  
Скрипт: `scripts/bump-version.mjs` (вызывается автоматически из `tauri:dev` / `tauri:build`).

---

## Требования

### Все платформы

- [Node.js](https://nodejs.org/) 18+ (рекомендуется 20+)
- [Rust](https://www.rust-lang.org/tools/install) (stable)
- npm

```powershell
cd d:\Develop\veyro
npm install
```

### Windows

- [WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)
- Visual Studio Build Tools — workload **Desktop development with C++**
- NSIS подтягивается Tauri при первой сборке
- **CMake 3.20+** — portable копия в `.tools/cmake` ставится скриптами автоматически
- **Vulkan SDK** — для GPU; portable в `.tools/vulkan` (или `vulkan_sdk.exe` в `.tools/` для bootstrap)

### macOS

- Xcode Command Line Tools
- CMake (`brew install cmake`)
- GPU: **Metal** (`local-whisper-metal`)

### Linux

- Зависимости Tauri + Vulkan (см. [Tauri prerequisites](https://tauri.app/start/prerequisites/))
- Быстрая установка: `./scripts/install-linux-dependencies.sh`

---

## Windows (основная платформа)

### Разработка

```powershell
npm run tauri:dev
```

На Windows dev **запускается с правами администратора** (UAC): так Veyro может вводить текст в приложения, которые сами работают «от имени администратора». Подтвердите запрос UAC (из Git Bash он часто всплывает отдельно — смотрите панель задач). Сборка идёт в `C:\veyro-target`.

Если после hot-reload появляется **LNK1120 / unresolved external** (например `AudioPipeline::start_capture_pipeline`), остановите dev и один раз очистите артефакты:

```powershell
cargo clean -p veyro --manifest-path src-tauri/Cargo.toml
npm run tauri:dev
```

Скрипт dev по умолчанию ставит `CARGO_INCREMENTAL=1` (`VEYRO_CARGO_INCREMENTAL=0` — отключить incremental на Windows, если нужна максимально «чистая» пересборка).

**Долго висит `998/1001: veyro`?** Это не «ещё 998 crate’ов», а **линковка** финального exe (Tauri + весь локальный ML-стек). Ускорение: incremental + `split-debuginfo = unpacked` (`src-tauri/.cargo/config.toml`), по умолчанию **`rust-lld`** если есть `rust-lld.exe` рядом с `rustc` (`VEYRO_DISABLE_FAST_LINK=1` — вернуть `link.exe`), не трогать `C:\veyro-target` между итерациями. Первая полная линковка всё равно минуты; после правки одного `.rs` — заметно быстрее.

**Диаризация (speakrs) / `cblas_dgemm` LNK2019:** при `local-diarization-speakrs` speakrs включает BLAS у общего `ndarray`, и линковка cdylib `polyvoice` тоже требует CBLAS (Intel MKL на x86_64). `npm run tauri:dev` / `tauri:build` перед `cargo` вызывают `scripts/set-diarization-blas-rustflags.ps1` (краткий путь к MKL из ocipkg + `RUSTFLAGS` с `/LIBPATH` для MSVC). Вручную: `powershell -File scripts/set-diarization-blas-rustflags.ps1 -RepoRoot .`, затем **в той же сессии** `cargo build …`. Обход без speakrs: `VEYRO_DISABLE_DIARIZATION_SPEAKRS=1`.

**Silero TE (libtorch):** при feature `silero-te` скрипт `scripts/ensure-libtorch.ps1` кладёт LibTorch 2.3.0 CPU в `.tools/libtorch/` и выставляет `LIBTORCH` (обходит битые частичные распаковки в `torch-sys` OUT_DIR). `npm run tauri:dev` / `tauri:build` также вызывают `scripts/stage-libtorch-dlls.ps1` (Intel MKL redist, DLL рядом с `veyro.exe` и в `debug/deps/`). Отключить Silero TE без VAD: `VEYRO_DISABLE_SILERO_TE=1`. Вручную: `powershell -File scripts/stage-libtorch-dlls.ps1 -RepoRoot . -Profile debug`. Если видите **Intel MKL FATAL ERROR** (`mkl_avx512.1.dll` / `mkl_def.1.dll`), убедитесь что `CARGO_TARGET_DIR=C:\veyro-target` (не другой каталог) и перезапустите dev после staging.

### Release + NSIS-инсталлятор

```powershell
npm run tauri:build
```

Локальная prod-сборка использует профиль **`release`** (быстрее линковка: без LTO, `codegen-units = 16`). Один проход `cargo build`, затем `tauri bundle` без повторной компиляции Rust.

Публикация на GitHub с максимальной оптимизацией бинарника:

```powershell
npm run tauri:build:dist
```

(профиль **`release-dist`**: thin LTO, `codegen-units = 1` — дольше, чуть компактнее exe.)

**Антивирус (Windows):** для ускорения сборки вручную добавьте в исключения AV каталоги репозитория, `.tools` и `C:\veyro-target` (Defender, Kaspersky и т.д.).

Скрипт автоматически:

1. Увеличивает версию (`bump-version.mjs`)
2. Выбирает features: `local-whisper-vulkan,local-llm-vulkan` (если есть Vulkan SDK)
3. Собирает llama.cpp, стейджит DLL, синхронизирует `tauri.windows.conf.json`
4. Создаёт portable EXE и NSIS installer

### Артефакты

| Файл | Путь |
|------|------|
| Portable EXE | `C:\veyro-target\release\veyro.exe` |
| NSIS installer | `C:\veyro-target\release\bundle\nsis\Veyro_<version>_x64-setup.exe` |
| Portable ZIP | `release\Veyro_x64-portable.zip` (если собран local-llm) |

Запуск release без установщика:

```powershell
npm run start:release
```

### Каталог сборки (Windows)

Dev и release **всегда** пишут артефакты в `C:\veyro-target` (без пробелов в пути — нужно для llama.cpp Vulkan).

Переопределение: `VEYRO_CARGO_TARGET_DIR` (не используйте пути с пробелами).

Перед **`tauri dev`** — **`prune-cargo-target.ps1 -DevSession`**: только дубликаты `*/build/<crate>-<oldhash>/` и старые `tauri-dev-*.log` (incremental и `deps` не трогаются, чтобы не пересобирать сотни крейтов). Перед **`tauri:build`** — полный prune: [`cargo-sweep`](https://github.com/hackcraft-de/cargo-sweep) `cargo sweep -t N` (`N` = `VEYRO_PRUNE_TARGET_DAYS`, по умолчанию **7**), иначе fallback с очисткой incremental. Принудительный полный sweep и перед dev: `VEYRO_PRUNE_EVERY_BUILD=1`. Отключить: `VEYRO_SKIP_TARGET_PRUNE=1`. Полная очистка: `cargo clean --manifest-path src-tauri/Cargo.toml` (долго).

При ошибке `vulkan-shaders-gen` скрипт автоматически вызывает `finish-llama-cpp-build.ps1` и повторяет сборку.

### Ошибка «localhost refused to connect»

Открыт **debug** exe без Vite. Для production — установщик или `npm run start:release`.  
Для разработки — только `npm run tauri:dev`.

---

## Автовыбор GPU и features

При сборке скрипты выбирают **максимальный** backend:

| Приоритет | Windows / Linux | macOS |
|-----------|-----------------|-------|
| 1 | Vulkan (`local-whisper-vulkan` + `local-llm-vulkan`) | Metal (`local-whisper-metal`) + `local-llm` |
| 2 | CUDA (только при `VEYRO_ALLOW_CUDA=1`, NVIDIA) | — |
| 3 | CPU (`local-whisper` + `local-llm`) | CPU |

Portable Vulkan SDK: положите `vulkan_sdk.exe` в `.tools/` — распакуется в `.tools/vulkan`.

После первой GPU-сборки приложение **один раз** включает «Использовать GPU» в настройках (можно выключить вручную).

### Cargo features

| Feature | Назначение |
|---------|------------|
| `local-whisper` | Локальный Whisper (CPU) |
| `local-whisper-vulkan` | Whisper + Vulkan GPU |
| `local-whisper-cuda` | Whisper + CUDA GPU |
| `local-whisper-metal` | Whisper + Metal (macOS) |
| `local-llm` | Локальный LLM (CPU) |
| `local-llm-vulkan` | LLM + Vulkan GPU |
| `local-llm-cuda` | LLM + CUDA GPU |
| `local-sherpa-stt` | Parakeet / Qwen3-ASR / GigaAM (sherpa-onnx, CPU) |
| `local-sherpa-directml` | sherpa + DirectML (Windows) |
| `local-sherpa-cuda` | sherpa + CUDA |

В `Cargo.toml` **нет default features** — полный локальный стек включают `npm run tauri:dev` / `tauri:build` через `resolve-local-features.ps1` (`--no-default-features --features …`). GPU-варианты (Vulkan/DirectML) подбирает тот же скрипт.

Модели sherpa скачиваются по запросу (`.tar.bz2` из [релизов k2-fsa](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models)) в `{models}/sherpa/…`. EP: CoreML (Apple Silicon), DirectML/CUDA при соответствующих features, иначе CPU.

---

## Отключение функционала (opt-out)

Переменные **отключают** части стека. Без них — полная сборка.

| Переменная | Эффект |
|------------|--------|
| `VEYRO_DISABLE_GPU=1` | Whisper и LLM на CPU (без Vulkan/CUDA) |
| `VEYRO_DISABLE_LOCAL_LLM=1` | Без локального LLM (нет «Оптимизация (ИИ)» offline) |
| `VEYRO_DISABLE_LOCAL_WHISPER=1` | Без локального Whisper (только OpenAI STT) |
| `VEYRO_DISABLE_SHERPA_STT=1` | Без sherpa-onnx (Parakeet / Qwen3 / GigaAM); только Whisper локально |
| `VEYRO_DISABLE_SEPARATION=1` | Без инструмента «Разделить вокал / минус» (`local-separation`) |
| `VEYRO_DISABLE_DIARIZATION=1` | Без опциональной диаризации в Audio→SRT (`local-diarization` / polyvoice) |
| `VEYRO_DISABLE_DIARIZATION_SPEAKRS=1` | Без speakrs в сборке (режим «Точно» останется на polyvoice VBx; веса по-прежнему качаются из приложения) |
| `VEYRO_DISABLE_VAD_SILERO=1` | Без Silero VAD (только WebRTC в детекторе речи) |
| `VEYRO_ALLOW_CUDA=1` | Разрешить авто-выбор CUDA вместо Vulkan (NVIDIA) |
| `VEYRO_CMAKE_PARALLEL` | Параллелизм `cmake --build` для llama.cpp (по умолчанию `1`; Rust компилируется отдельно) |
| `VEYRO_CARGO_JOBS` | Параллелизм `cargo -j` (по умолчанию `14`) |
| `VEYRO_CARGO_INCREMENTAL` | `CARGO_INCREMENTAL` для dev (по умолчанию `1`; `0` — выключить) |
| `VEYRO_DISABLE_FAST_LINK` | Не использовать `rust-lld` для dev (MSVC `link.exe`) |
| `VEYRO_SKIP_TARGET_PRUNE` | Не чистить `CARGO_TARGET_DIR` перед dev/build |
| `VEYRO_PRUNE_EVERY_BUILD` | Полный `cargo sweep` и перед dev (по умолчанию dev — только quick trim) |
| `VEYRO_PRUNE_TARGET_DAYS` | Порог «не использовалось N дней» для `cargo sweep -t` при release/full prune (по умолчанию `7`) |
| `VEYRO_RELEASE_PROFILE` | Cargo-профиль release: по умолчанию быстрый `release`; для GitHub — `release-dist` или `npm run tauri:build:dist` |
| `VEYRO_CARGO_TARGET_DIR` | Переопределить каталог сборки (по умолчанию `C:\veyro-target`) |

Модели разделения: **Quality** / **Fast** — [musetric/vocal-separation-roformer-onnx](https://huggingface.co/musetric/vocal-separation-roformer-onnx) (`syhft_core_t1100.onnx` + `.onnx.data`, STFT на стороне Veyro, CPU); **Legacy** — [StemSplitio/htdemucs-ft-vocals-onnx](https://huggingface.co/StemSplitio/htdemucs-ft-vocals-onnx). Расширенный режим «разбить минус на инструменты» — отдельный бандл **multi-stem** [StemSplitio/htdemucs-6s-onnx](https://huggingface.co/StemSplitio/htdemucs-6s-onnx) (`htdemucs_6s_fp16weights.onnx`); скачивается только при первом использовании, запускается вторым независимым проходом по **исходному миксу** (не по `_instrumental`). После обновления перекачайте модели из окна инструмента (старые silverdaw `folded_fp16_webgpu` больше не используются).

Устаревшие (не рекомендуются): `VEYRO_WHISPER_FEATURE`, `VEYRO_LLM_FEATURE` — жёстко задают feature; используйте opt-out флаги выше.

Примеры:

```powershell
# CPU-only, но локальный Whisper + LLM
$env:VEYRO_DISABLE_GPU = "1"
npm run tauri:build

# Только Whisper, без локального LLM
$env:VEYRO_DISABLE_LOCAL_LLM = "1"
npm run tauri:build

# Минимальная облачная сборка (OpenAI)
$env:VEYRO_DISABLE_LOCAL_WHISPER = "1"
$env:VEYRO_DISABLE_LOCAL_LLM = "1"
npm run tauri:build
```

---

## macOS

```bash
npm run tauri:dev:mac
CI=true npm run tauri:build:mac
```

По умолчанию: `local-whisper-metal,local-llm`. Opt-out — те же `VEYRO_DISABLE_*`.

Apple Silicon: автоматически `--target aarch64-apple-darwin`.

Подробности: DMG, подпись, разрешения, `CI=true` — см. исторические заметки в git или разделы ниже при необходимости.

---

## Linux

PowerShell-скрипты Windows не используются. Полный стек вручную:

```bash
npm run tauri dev -- --features local-whisper-vulkan,local-llm-vulkan
npm run tauri build -- --features local-whisper-vulkan,local-llm-vulkan
```

Нужны `libvulkan-dev`, `vulkan-tools`, драйверы. Проверка: `vulkaninfo --summary`.

---

## Модели

### Локальная модель речи (семейство + квантизация)

В настройках **Голос → Локальная модель речи** выбираются **семейство** (Whisper, Sherpa или Large SLM) и **квантизация** (Q4/Q5/Q8 для Whisper, INT8/FP16/FP32 для Parakeet, INT8 для GigaAM/Canary, Q4/Q8 для Granite). Характеристики (размер, RAM/VRAM, скорость) показываются под селектами.

| Семейство | Квант | Источник |
|-----------|-------|----------|
| Whisper * | Legacy | `ggml-{size}.bin` (HF ggerganov/whisper.cpp) |
| Whisper * | Q4/Q5/Q8 | `ggml-{size}-q4_0.bin`, `-q5_0`/`-q5_1`, `-q8_0` |
| Parakeet TDT 0.6B v3 | INT8 | k2-fsa `asr-models` (официально) |
| Parakeet TDT 0.6B v3 | FP16/FP32 | Hugging Face (Yiivgeny, third-party) |
| Qwen3-ASR 0.6B / 1.7B | INT8 | k2-fsa `asr-models` |
| GigaAM v3 e2e RNNT | INT8 | k2-fsa `asr-models` (punct transducer, `feature_dim=64`) |
| GigaAM v3 e2e CTC | INT8 | k2-fsa `asr-models` (punct CTC, `feature_dim=64`) |
| Canary-Qwen 2.5B | INT8 | sidecar NeMo SALM + Optimum Quanto (HF `nvidia/canary-qwen-2.5b`) |
| Granite Speech 3.3 8B | Q4/Q8 | sidecar CrispASR + GGUF (`cstr/granite-speech-3.3-8b-GGUF`); **live** dictation uses `crispasr --stream --stream-json` when streaming STT is enabled |
| Sherpa streaming Zipformer EN / RU | INT8 | отдельные **online** tar из [k2-fsa/sherpa-onnx releases](https://github.com/k2-fsa/sherpa-onnx/releases) (`sherpa-onnx-streaming-zipformer-en-2023-06-26`, `sherpa-onnx-streaming-zipformer-small-ru-vosk-int8-2025-08-16`); не путать с offline Parakeet/GigaAM |

Sherpa-бандлы: `%AppData%\Veyro\models\sherpa\{family}\{int8|fp16|fp32}\`.  
Sidecar: `%AppData%\Veyro\models\sidecar\{family}\{quant}\`.  
Whisper-файлы: `%AppData%\Veyro\models\`.  
Старые установки Sherpa INT8 без подпапки quant по-прежнему распознаются.

Скачивание: **Download model** в том же блоке. Canary требует Python 3 + NeMo; Granite — бинарь CrispASR рядом с GGUF (или в PATH).

### LLM

Скачивание: **Advanced → локальная LLM → Download model**.  
Каталог задаётся в настройках (по умолчанию рядом с Whisper models).

---

## AI skills

Markdown в каталоге skills — system prompt для режима «Свой skill…».  
Импорт через Advanced или копирование `.md` в папку skills пользователя.

---

## Полезные команды

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
npm run build
npx tauri icon src-tauri/icons/icon.png
```

---

## Переменные окружения (сводка)

| Переменная | Назначение |
|------------|------------|
| `RUST_LOG=debug` | Подробные логи |
| `VEYRO_DISABLE_GPU` | CPU вместо GPU |
| `VEYRO_DISABLE_LOCAL_LLM` | Без локального LLM |
| `VEYRO_DISABLE_LOCAL_WHISPER` | Без локального Whisper |
| `VEYRO_DISABLE_SHERPA_STT` | Без sherpa-onnx (Parakeet / Qwen3 / GigaAM) |
| `VEYRO_DISABLE_VAD_SILERO` | Без Silero VAD (WebRTC-only) |
| `VEYRO_ALLOW_CUDA=1` | Auto-CUDA (NVIDIA) |
| `VULKAN_SDK` | Путь к Vulkan SDK |
| `CUDA_PATH` | Путь к CUDA Toolkit |
| `VEYRO_CARGO_TARGET_DIR` | Каталог сборки Rust (по умолчанию `C:\veyro-target`) |
| `TAURI_SIGNING_PRIVATE_KEY` | Подпись обновлений |

API key задаётся только через UI (OS keyring).

---

## IPC: TypeScript bindings (tauri-specta)

Типы и `commands` для WebView генерируются из Rust в [`src/generated/bindings.ts`](../src/generated/bindings.ts). Файл **в git**, чтобы frontend-сборка не требовала Rust.

Обновление после изменений IPC/DTO:

```powershell
npm run export-ipc-bindings
```

На Windows скрипт задаёт `__COMPAT_LAYER=RunAsInvoker` (основной exe собран с `requireAdministrator`). В CI (Linux) проверка: `cargo run --no-default-features --bin export-bindings` и `git diff --exit-code src/generated/bindings.ts`.

---

## CI

| Платформа | Команда |
|-----------|---------|
| Windows x64 (локально) | `npm run tauri:build` |
| Windows x64 (релиз GitHub) | `npm run tauri:build:dist` |
| macOS ARM | `CI=true npm run tauri:build:mac` |
| Linux x64 | `npm run tauri build -- --features local-whisper-vulkan,local-llm-vulkan` |

Каждая платформа собирается на своей ОС.
