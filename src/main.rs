use glam::{Mat4, Vec3};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{ffi::c_void, time::Instant};
use windows::{
    core::{PCSTR, Result},
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::{D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0, D3D_DRIVER_TYPE_HARDWARE},
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Direct3D::Fxc::D3DCompile,
        },
    },
};
use winit::{
    event::{DeviceEvent, ElementState, Event, KeyEvent, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, WindowBuilder},
};

const VS: &[u8] = b"
cbuffer Camera : register(b0) { float4x4 mvp; };
struct Out { float4 pos : SV_POSITION; float3 color : COLOR; };
Out main(uint id : SV_VertexID) {
    float3 p[36] = {
      float3(-1,-1,-1),float3(-1,1,-1),float3(1,1,-1), float3(-1,-1,-1),float3(1,1,-1),float3(1,-1,-1),
      float3(-1,-1,1),float3(1,1,1),float3(-1,1,1), float3(-1,-1,1),float3(1,-1,1),float3(1,1,1),
      float3(-1,1,-1),float3(-1,1,1),float3(1,1,1), float3(-1,1,-1),float3(1,1,1),float3(1,1,-1),
      float3(-1,-1,-1),float3(1,-1,1),float3(-1,-1,1), float3(-1,-1,-1),float3(1,-1,-1),float3(1,-1,1),
      float3(-1,-1,-1),float3(-1,-1,1),float3(-1,1,1), float3(-1,-1,-1),float3(-1,1,1),float3(-1,1,-1),
      float3(1,-1,-1),float3(1,1,1),float3(1,-1,1), float3(1,-1,-1),float3(1,1,-1),float3(1,1,1)
    };
    float3 c[6] = {float3(.9,.25,.2),float3(.2,.8,.3),float3(.9,.8,.2),float3(.25,.35,.95),float3(.8,.35,.85),float3(.2,.8,.85)};
    Out o; o.pos = mul(mvp, float4(p[id],1)); o.color = c[id/6]; return o;
}";
const PS: &[u8] = b"
struct In { float4 pos : SV_POSITION; float3 color : COLOR; };
float4 main(In i) : SV_TARGET { return float4(i.color,1); }
";

#[repr(C)]
#[derive(Clone, Copy)]
struct CameraBuffer { mvp: [[f32; 4]; 4] }

struct Camera {
    position: Vec3, yaw: f32, pitch: f32, keys: [bool; 6], locked: bool,
}
impl Camera {
    fn new() -> Self { Self { position: Vec3::new(0.0,0.0,-5.0), yaw: 0.0, pitch: 0.0, keys:[false;6], locked:false } }
    fn forward(&self) -> Vec3 {
        Vec3::new(self.yaw.sin()*self.pitch.cos(), self.pitch.sin(), self.yaw.cos()*self.pitch.cos()).normalize()
    }
    fn update(&mut self, dt:f32) {
        let f=self.forward(); let right=f.cross(Vec3::Y).normalize_or_zero();
        let speed=5.0*dt;
        if self.keys[0] { self.position += f*speed; }
        if self.keys[1] { self.position -= f*speed; }
        if self.keys[2] { self.position -= right*speed; }
        if self.keys[3] { self.position += right*speed; }
        if self.keys[4] { self.position.y += speed; }
        if self.keys[5] { self.position.y -= speed; }
    }
    fn view_projection(&self,w:f32,h:f32)->Mat4 {
        let view=Mat4::look_at_rh(self.position,self.position+self.forward(),Vec3::Y);
        Mat4::perspective_rh(70f32.to_radians(),w/h,0.1,100.0)*view
    }
}

struct Renderer {
    device: ID3D11Device, context: ID3D11DeviceContext, swap: IDXGISwapChain,
    rtv: Option<ID3D11RenderTargetView>, depth: Option<ID3D11DepthStencilView>,
    _depth_tex: ID3D11Texture2D, vs: ID3D11VertexShader, ps: ID3D11PixelShader,
    constants: ID3D11Buffer, width:u32, height:u32,
}
impl Renderer {
    unsafe fn new(hwnd:HWND,w:u32,h:u32)->Result<Self> {
        let desc=DXGI_SWAP_CHAIN_DESC {
            BufferDesc:DXGI_MODE_DESC { Width:w, Height:h, RefreshRate:DXGI_RATIONAL{Numerator:60,Denominator:1}, Format:DXGI_FORMAT_R8G8B8A8_UNORM, ScanlineOrdering:DXGI_MODE_SCANLINE_ORDER_UNSPECIFIED, Scaling:DXGI_MODE_SCALING_UNSPECIFIED },
            SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0}, BufferUsage:DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount:2, OutputWindow:hwnd, Windowed:true, SwapEffect:DXGI_SWAP_EFFECT_DISCARD, Flags:0,
        };
        let mut swap=None; let mut device=None; let mut context=None; let mut level=D3D_FEATURE_LEVEL(0);
        D3D11CreateDeviceAndSwapChain(None,D3D_DRIVER_TYPE_HARDWARE,HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,Some(&[D3D_FEATURE_LEVEL_11_0]),D3D11_SDK_VERSION,
            Some(&desc),Some(&mut swap),Some(&mut device),Some(&mut level),Some(&mut context))?;
        let device=device.unwrap(); let context=context.unwrap(); let swap=swap.unwrap();
        let back:ID3D11Texture2D=swap.GetBuffer(0)?;
        let mut rtv=None; device.CreateRenderTargetView(&back,None,Some(&mut rtv))?;
        let depth_desc=D3D11_TEXTURE2D_DESC{Width:w,Height:h,MipLevels:1,ArraySize:1,Format:DXGI_FORMAT_D24_UNORM_S8_UINT,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Usage:D3D11_USAGE_DEFAULT,BindFlags:D3D11_BIND_DEPTH_STENCIL.0 as u32,CPUAccessFlags:0,MiscFlags:0};
        let mut depth_tex=None; device.CreateTexture2D(&depth_desc,None,Some(&mut depth_tex))?;
        let depth_tex=depth_tex.unwrap(); let mut depth=None; device.CreateDepthStencilView(&depth_tex,None,Some(&mut depth))?;
        let vs_blob=compile(VS,b"main\0",b"vs_4_0\0")?; let ps_blob=compile(PS,b"main\0",b"ps_4_0\0")?;
        let mut vs=None; device.CreateVertexShader(vs_blob.GetBufferPointer(),vs_blob.GetBufferSize(),None,Some(&mut vs))?;
        let mut ps=None; device.CreatePixelShader(ps_blob.GetBufferPointer(),ps_blob.GetBufferSize(),None,Some(&mut ps))?;
        let cb_desc=D3D11_BUFFER_DESC{ByteWidth:64,Usage:D3D11_USAGE_DEFAULT,BindFlags:D3D11_BIND_CONSTANT_BUFFER.0 as u32,CPUAccessFlags:0,MiscFlags:0,StructureByteStride:0};
        let mut constants=None; device.CreateBuffer(&cb_desc,None,Some(&mut constants))?;
        let mut rtv=rtv.unwrap(); let mut depth=depth.unwrap();
        context.OMSetRenderTargets(Some(&[Some(rtv.clone())]),Some(&depth));
        let vp=D3D11_VIEWPORT{TopLeftX:0.0,TopLeftY:0.0,Width:w as f32,Height:h as f32,MinDepth:0.0,MaxDepth:1.0};
        context.RSSetViewports(Some(&[vp]));
        Ok(Self{device,context,swap,rtv:Some(rtv),depth:Some(depth),_depth_tex:depth_tex,vs:vs.unwrap(),ps:ps.unwrap(),constants:constants.unwrap(),width:w,height:h})
    }
    unsafe fn resize(&mut self,w:u32,h:u32)->Result<()> {
        if w==0||h==0{return Ok(())}
        self.context.OMSetRenderTargets(None,None);
        // Release all references to the old swap-chain buffers before ResizeBuffers.
        self.rtv=None;
        self.depth=None;
        self._depth_tex=self.device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC{Width:1,Height:1,MipLevels:1,ArraySize:1,Format:DXGI_FORMAT_D24_UNORM_S8_UINT,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Usage:D3D11_USAGE_DEFAULT,BindFlags:D3D11_BIND_DEPTH_STENCIL.0 as u32,CPUAccessFlags:0,MiscFlags:0},
            None,Some(&mut None)
        ).ok().and_then(|_|None).unwrap_or_else(|| self._depth_tex.clone());
        self.swap.ResizeBuffers(0,w,h,DXGI_FORMAT_UNKNOWN,0)?;
        let back:ID3D11Texture2D=self.swap.GetBuffer(0)?;
        let mut r=None;self.device.CreateRenderTargetView(&back,None,Some(&mut r))?;self.rtv=r;
        let dd=D3D11_TEXTURE2D_DESC{Width:w,Height:h,MipLevels:1,ArraySize:1,Format:DXGI_FORMAT_D24_UNORM_S8_UINT,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Usage:D3D11_USAGE_DEFAULT,BindFlags:D3D11_BIND_DEPTH_STENCIL.0 as u32,CPUAccessFlags:0,MiscFlags:0};
        let mut tex=None;self.device.CreateTexture2D(&dd,None,Some(&mut tex))?;let tex=tex.unwrap();
        let mut d=None;self.device.CreateDepthStencilView(&tex,None,Some(&mut d))?;self.depth=d;
        self._depth_tex=tex;
        self.width=w;self.height=h;
        let vp=D3D11_VIEWPORT{TopLeftX:0.0,TopLeftY:0.0,Width:w as f32,Height:h as f32,MinDepth:0.0,MaxDepth:1.0};
        self.context.RSSetViewports(Some(&[vp]));Ok(())
    }
    unsafe fn draw(&self,camera:&Camera) {
        let clear=[0.48,0.68,0.88,1.0];
        self.context.OMSetRenderTargets(Some(&[self.rtv.clone()]),self.depth.as_ref());
        self.context.ClearRenderTargetView(self.rtv.as_ref().unwrap(),&clear);
        self.context.ClearDepthStencilView(self.depth.as_ref().unwrap(),D3D11_CLEAR_DEPTH|D3D11_CLEAR_STENCIL,1.0,0);
        let mvp=camera.view_projection(self.width as f32,self.height as f32);
        let data=CameraBuffer{mvp:mvp.to_cols_array_2d()};
        self.context.UpdateSubresource(&self.constants,0,None,&data as *const _ as *const c_void,0,0);
        self.context.VSSetShader(Some(&self.vs),None);self.context.PSSetShader(Some(&self.ps),None);
        self.context.VSSetConstantBuffers(0,Some(&[Some(self.constants.clone())]));
        self.context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.context.Draw(36,0);
        let _=self.swap.Present(1,0);
    }
}
unsafe fn compile(src:&[u8],entry:&[u8],target:&[u8])->Result<ID3DBlob>{
    let mut code=None;let mut errors=None;
    D3DCompile(src.as_ptr() as _,src.len(),PCSTR::null(),None,None,PCSTR(entry.as_ptr()),PCSTR(target.as_ptr()),0,0,Some(&mut code),Some(&mut errors))?;
    Ok(code.unwrap())
}

fn main()->Result<()> {
    let event_loop=EventLoop::new().expect("event loop");
    let window=WindowBuilder::new().with_title("Rust Voxel Engine - Direct3D 11 | WASD + Mouse")
        .with_inner_size(winit::dpi::LogicalSize::new(960.0,540.0)).build(&event_loop).expect("window");
    let hwnd=match window.window_handle().expect("window handle").as_raw(){
        RawWindowHandle::Win32(h)=>HWND(h.hwnd.get() as *mut c_void),
        _=>panic!("This renderer requires Windows"),
    };
    let size=window.inner_size();
    let mut renderer=unsafe{Renderer::new(hwnd,size.width.max(1),size.height.max(1))?};
    let mut camera=Camera::new();let mut last=Instant::now();
    event_loop.run(move |event,target|{
        target.set_control_flow(ControlFlow::Poll);
        match event {
            Event::WindowEvent{window_id,event} if window_id==window.id()=>match event {
                WindowEvent::CloseRequested=>target.exit(),
                WindowEvent::Resized(s)=>unsafe{let _=renderer.resize(s.width,s.height);},
                WindowEvent::KeyboardInput{event:KeyEvent{physical_key:PhysicalKey::Code(code),state,..},..}=>{
                    let down=state==ElementState::Pressed;
                    match code {
                        KeyCode::KeyW=>camera.keys[0]=down,KeyCode::KeyS=>camera.keys[1]=down,
                        KeyCode::KeyA=>camera.keys[2]=down,KeyCode::KeyD=>camera.keys[3]=down,
                        KeyCode::Space=>camera.keys[4]=down,KeyCode::ShiftLeft=>camera.keys[5]=down,
                        KeyCode::Escape if down=>{camera.locked=false;let _=window.set_cursor_grab(CursorGrabMode::None);window.set_cursor_visible(true);},
                        _=>{}
                    }
                },
                WindowEvent::MouseInput{state:ElementState::Pressed,..} if !camera.locked=>{
                    camera.locked=window.set_cursor_grab(CursorGrabMode::Locked).or_else(|_|window.set_cursor_grab(CursorGrabMode::Confined)).is_ok();
                    if camera.locked{window.set_cursor_visible(false);}
                },
                WindowEvent::RedrawRequested=>{
                    let now=Instant::now();let dt=(now-last).as_secs_f32().min(0.05);last=now;
                    camera.update(dt);unsafe{renderer.draw(&camera);}
                },
                _=>{}
            },
            Event::DeviceEvent{event:DeviceEvent::MouseMotion{delta},..} if camera.locked=>{
                camera.yaw+=(delta.0 as f32)*0.002;camera.pitch-=(delta.1 as f32)*0.002;
                camera.pitch=camera.pitch.clamp(-1.54,1.54);
            },
            Event::AboutToWait=>window.request_redraw(),
            _=>{}
        }
    }).expect("event loop failed");
    Ok(())
}
