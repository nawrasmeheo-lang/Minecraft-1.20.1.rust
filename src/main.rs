use windows::{
    core::Result,
    Win32::Graphics::Direct3D::{
        D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0, D3D_DRIVER_TYPE_HARDWARE,
    },
    Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
    },
};

use winit::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    window::WindowBuilder,
};

fn create_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    let mut feature_level = D3D_FEATURE_LEVEL(0);

    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut feature_level),
            Some(&mut context),
        )?;
    }

    let device = device.expect("D3D11CreateDevice succeeded without returning a device");
    let context = context.expect("D3D11CreateDevice succeeded without returning a context");

    println!("Direct3D 11 device created. Feature level: 0x{:X}", feature_level.0);
    Ok((device, context))
}

fn main() -> Result<()> {
    // Create the native Direct3D 11 device before opening the window.
    // The device/context are kept alive for the lifetime of the application.
    let (_device, _context) = create_d3d11_device()?;

    let event_loop = EventLoop::new().expect("failed to create event loop");
    let window = WindowBuilder::new()
        .with_title("Rust Voxel Engine - Direct3D 11")
        .with_inner_size(winit::dpi::LogicalSize::new(960.0, 540.0))
        .build(&event_loop)
        .expect("failed to create window");

    event_loop
        .run(move |event, target| {
            target.set_control_flow(ControlFlow::Poll);

            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    window_id,
                } if window_id == window.id() => target.exit(),

                Event::WindowEvent {
                    event: WindowEvent::RedrawRequested,
                    window_id,
                } if window_id == window.id() => {
                    // Swap chain and rendering will be added in the next engine step.
                }

                Event::AboutToWait => window.request_redraw(),
                _ => {}
            }
        })
        .expect("event loop failed");

    Ok(())
}
