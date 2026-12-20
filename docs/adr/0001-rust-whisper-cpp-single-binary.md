# Rust + static whisper.cpp: a single binary

Palique needed local transcription on GPU or CPU, a tray, and text insertion with
the lightest possible executable and without `sudo`. Rust with `whisper-rs`
(whisper.cpp statically linked) was chosen over Python with
faster-whisper/CTranslate2 (pulls in a runtime, CTranslate2, and cuDNN 9) or
plain C++ (more costly to maintain for IPC and tray). The result is a single
binary of ~55 MB with CUDA compiled only for the GPU architecture
(`CMAKE_CUDA_ARCHITECTURES`), or ~4 MB in CPU-only builds; the cost is that
building with CUDA takes several minutes and requires `nvcc`.
