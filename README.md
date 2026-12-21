# Rust Voxel Engine (Direct3D 11)

A Windows-first voxel-engine starter written in Rust.

## Current stage

- Creates a native Direct3D 11 hardware device.
- Opens a desktop window with winit.
- GitHub Actions checks and builds a Windows release executable.

This is an initialization scaffold, not a rendered voxel engine yet. The next stages are a DXGI swap chain, render target and depth buffer, shaders, an FPS camera, and voxel chunk meshing.

## Build locally

Install the stable Rust toolchain and Visual Studio C++ Build Tools, then run:

```powershell
cargo check
cargo run --release
```

## GitHub Actions

Every push or pull request targeting `main` runs the Windows build. Download the `voxel-engine-windows-x64` artifact from the successful Actions run.
