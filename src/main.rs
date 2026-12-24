use glam::{Mat4, Vec3};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{collections::HashMap, ffi::c_void, time::Instant};
use windows::{
    core::{PCSTR, Result},
    Win32::{
        Foundation::{BOOL, HMODULE, HWND},
        Graphics::{
            Direct3D::{D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0, D3D_DRIVER_TYPE_HARDWARE, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_PRIMITIVE_TOPOLOGY_LINELIST, ID3DBlob},
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Direct3D::Fxc::D3DCompile,
        },
    },
};
mod world_engine;
mod world;
mod texture;
mod physics;
mod resources;
mod entity_engine;
mod block_assets;
use world::{Block, Vertex, World};
use physics::{raycast, ControllerInput, ControllerSettings, PlayerPhysics};
use winit::{
    event::{DeviceEvent, ElementState, Event, KeyEvent, MouseButton, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, WindowBuilder},
};

const VS: &[u8] = br#"
cbuffer Camera : register(b0) { float4x4 mvp; };
struct In { float3 pos : POSITION; float3 color : COLOR; float2 uv : TEXCOORD0; };
struct Out { float4 pos : SV_POSITION; float3 color : COLOR; float2 uv : TEXCOORD0; };
Out main(In v) { Out o; o.pos=mul(mvp,float4(v.pos,1)); o.color=v.color; o.uv=v.uv; return o; }
"#;
const PS: &[u8] = br#"
Texture2D atlas : register(t0); SamplerState atlas_sampler : register(s0);
struct In { float4 pos : SV_POSITION; float3 color : COLOR; float2 uv : TEXCOORD0; };
float4 main(In i) : SV_TARGET { float4 texel=atlas.Sample(atlas_sampler, i.uv); clip(texel.a-0.01); return texel * float4(i.color,1); }
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct CameraBuffer { mvp: [[f32; 4]; 4] }

struct Camera {
    position: Vec3, yaw: f32, pitch: f32, keys: [bool; 7], locked: bool, sensitivity: f32,
}
impl Camera {
    fn new() -> Self { Self { position: Vec3::new(0.0,0.0,-5.0), yaw: 0.0, pitch: 0.0, keys:[false;7], locked:false, sensitivity:std::env::var("VOXEL_SENSITIVITY").ok().and_then(|v|v.parse::<f32>().ok()).filter(|v|v.is_finite()&&*v>0.0).unwrap_or(0.002) } }
    fn forward(&self) -> Vec3 {
        Vec3::new(self.yaw.sin()*self.pitch.cos(), self.pitch.sin(), self.yaw.cos()*self.pitch.cos()).normalize()
    }
    fn wish(&self) -> Vec3 {
        let f=Vec3::new(self.forward().x,0.0,self.forward().z).normalize_or_zero();
        let right=f.cross(Vec3::Y).normalize_or_zero(); let mut v=Vec3::ZERO;
        if self.keys[0]{v+=f;} if self.keys[1]{v-=f;} if self.keys[2]{v-=right;} if self.keys[3]{v+=right;}
        v.normalize_or_zero()*5.0
    }
    fn view_projection(&self,w:f32,h:f32)->Mat4 {
        let view=Mat4::look_at_rh(self.position,self.position+self.forward(),Vec3::Y);
        Mat4::perspective_rh(70f32.to_radians(),w/h,0.1,220.0)*view
    }
}

struct Renderer {
    device: ID3D11Device, context: ID3D11DeviceContext, swap: IDXGISwapChain,
    rtv: Option<ID3D11RenderTargetView>, depth: Option<ID3D11DepthStencilView>,
    _depth_tex: Option<ID3D11Texture2D>, vs: ID3D11VertexShader, ps: ID3D11PixelShader,
    constants: ID3D11Buffer, input_layout: ID3D11InputLayout, world_buffers: HashMap<(i32,i32),(ID3D11Buffer,u32)>, entity_textures:HashMap<entity_engine::EntityKind,ID3D11ShaderResourceView>, atlas_view: ID3D11ShaderResourceView, atlas_sampler: ID3D11SamplerState, blend_state: ID3D11BlendState, width:u32, height:u32,
}
impl Renderer {
    unsafe fn new(hwnd:HWND,w:u32,h:u32, resource_manager: &crate::resources::ResourceManager, block_models: &crate::block_assets::BlockModelRegistry)->Result<Self> {
        let desc=DXGI_SWAP_CHAIN_DESC {
            BufferDesc:DXGI_MODE_DESC { Width:w, Height:h, RefreshRate:DXGI_RATIONAL{Numerator:60,Denominator:1}, Format:DXGI_FORMAT_R8G8B8A8_UNORM, ScanlineOrdering:DXGI_MODE_SCANLINE_ORDER_UNSPECIFIED, Scaling:DXGI_MODE_SCALING_UNSPECIFIED },
            SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0}, BufferUsage:DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount:2, OutputWindow:hwnd, Windowed:BOOL(1), SwapEffect:DXGI_SWAP_EFFECT_DISCARD, Flags:0,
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
        let mut vs=None; let vs_bytes=std::slice::from_raw_parts(vs_blob.GetBufferPointer() as *const u8,vs_blob.GetBufferSize());
        device.CreateVertexShader(vs_bytes,None,Some(&mut vs))?;
        let elements=[
            D3D11_INPUT_ELEMENT_DESC{SemanticName:PCSTR(b"POSITION\0".as_ptr()),SemanticIndex:0,Format:DXGI_FORMAT_R32G32B32_FLOAT,InputSlot:0,AlignedByteOffset:0,InputSlotClass:D3D11_INPUT_PER_VERTEX_DATA,InstanceDataStepRate:0},
            D3D11_INPUT_ELEMENT_DESC{SemanticName:PCSTR(b"COLOR\0".as_ptr()),SemanticIndex:0,Format:DXGI_FORMAT_R32G32B32_FLOAT,InputSlot:0,AlignedByteOffset:12,InputSlotClass:D3D11_INPUT_PER_VERTEX_DATA,InstanceDataStepRate:0},
            D3D11_INPUT_ELEMENT_DESC{SemanticName:PCSTR(b"TEXCOORD\0".as_ptr()),SemanticIndex:0,Format:DXGI_FORMAT_R32G32_FLOAT,InputSlot:0,AlignedByteOffset:24,InputSlotClass:D3D11_INPUT_PER_VERTEX_DATA,InstanceDataStepRate:0},
        ];
        let mut input_layout=None;device.CreateInputLayout(&elements,vs_bytes,Some(&mut input_layout))?;
        let mut ps=None; let ps_bytes=std::slice::from_raw_parts(ps_blob.GetBufferPointer() as *const u8,ps_blob.GetBufferSize());
        device.CreatePixelShader(ps_bytes,None,Some(&mut ps))?;
        let atlas = crate::texture::TextureAtlas::from_model_registry(resource_manager, block_models)
            .map_err(|e| windows::core::Error::new(windows::core::HRESULT(0x80004005u32 as i32), format!("Texture atlas: {e}")))?;
        let atlas_desc = D3D11_TEXTURE2D_DESC { Width: atlas.image.width(), Height: atlas.image.height(), MipLevels: 1, ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC{Count:1,Quality:0}, Usage:D3D11_USAGE_DEFAULT,
            BindFlags:D3D11_BIND_SHADER_RESOURCE.0 as u32, CPUAccessFlags:0, MiscFlags:0 };
        let atlas_data = D3D11_SUBRESOURCE_DATA { pSysMem: atlas.image.as_raw().as_ptr() as *const c_void,
            SysMemPitch: atlas.image.width()*4, SysMemSlicePitch:0 };
        let mut atlas_texture = None;
        device.CreateTexture2D(&atlas_desc, Some(&atlas_data), Some(&mut atlas_texture))?;
        let mut atlas_view = None;
        device.CreateShaderResourceView(&atlas_texture.unwrap(), None, Some(&mut atlas_view))?;
        let sampler_desc = D3D11_SAMPLER_DESC { Filter:D3D11_FILTER_MIN_MAG_MIP_POINT, AddressU:D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV:D3D11_TEXTURE_ADDRESS_CLAMP, AddressW:D3D11_TEXTURE_ADDRESS_CLAMP, MipLODBias:0.0,
            MaxAnisotropy:1, ComparisonFunc:D3D11_COMPARISON_NEVER, BorderColor:[0.0;4], MinLOD:0.0, MaxLOD:f32::MAX };
        let mut atlas_sampler = None;
        device.CreateSamplerState(&sampler_desc, Some(&mut atlas_sampler))?;
        let blend_desc=D3D11_BLEND_DESC{AlphaToCoverageEnable:BOOL(0),IndependentBlendEnable:BOOL(0),RenderTarget:[D3D11_RENDER_TARGET_BLEND_DESC{BlendEnable:BOOL(1),SrcBlend:D3D11_BLEND_SRC_ALPHA,DestBlend:D3D11_BLEND_INV_SRC_ALPHA,BlendOp:D3D11_BLEND_OP_ADD,SrcBlendAlpha:D3D11_BLEND_ONE,DestBlendAlpha:D3D11_BLEND_INV_SRC_ALPHA,BlendOpAlpha:D3D11_BLEND_OP_ADD,RenderTargetWriteMask:D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8};8]};
        let mut blend_state=None;device.CreateBlendState(&blend_desc,Some(&mut blend_state))?;
        let cb_desc=D3D11_BUFFER_DESC{ByteWidth:64,Usage:D3D11_USAGE_DEFAULT,BindFlags:D3D11_BIND_CONSTANT_BUFFER.0 as u32,CPUAccessFlags:0,MiscFlags:0,StructureByteStride:0};
        let mut constants=None; device.CreateBuffer(&cb_desc,None,Some(&mut constants))?;
        let mut rtv=rtv.unwrap(); let mut depth=depth.unwrap();
        context.OMSetRenderTargets(Some(&[Some(rtv.clone())]),Some(&depth));
        let vp=D3D11_VIEWPORT{TopLeftX:0.0,TopLeftY:0.0,Width:w as f32,Height:h as f32,MinDepth:0.0,MaxDepth:1.0};
        context.RSSetViewports(Some(&[vp]));
        Ok(Self{device,context,swap,rtv:Some(rtv),depth:Some(depth),_depth_tex:Some(depth_tex),vs:vs.unwrap(),ps:ps.unwrap(),constants:constants.unwrap(),input_layout:input_layout.unwrap(),world_buffers:HashMap::new(),entity_textures:HashMap::new(),atlas_view:atlas_view.unwrap(),atlas_sampler:atlas_sampler.unwrap(),blend_state:blend_state.unwrap(),width:w,height:h})
    }
    unsafe fn reload_resources(&mut self, resources: &mut crate::resources::ResourceManager, world: &mut World) -> Result<()> {
        resources.reload();
        for message in resources.diagnostics() {
            eprintln!("[resources] {message}");
        }
        let models = crate::block_assets::BlockModelRegistry::load(resources, &[
            "grass_block", "dirt", "stone", "water", "sand", "snow", "oak_log",
            "oak_leaves", "coal_ore", "iron_ore", "gold_ore", "diamond_ore",
            "gravel", "bedrock", "cactus", "dandelion", "oak_slab", "oak_stairs",
            "oak_fence", "oak_door", "glass"
        ]);
        world.set_block_models(models.clone());
        let atlas = crate::texture::TextureAtlas::from_model_registry(resources, &models)
            .map_err(|e| windows::core::Error::new(windows::core::HRESULT(0x80004005u32 as i32), format!("Resource reload failed: {e}")))?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: atlas.image.width(), Height: atlas.image.height(), MipLevels: 1, ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0, MiscFlags: 0,
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: atlas.image.as_raw().as_ptr() as *const c_void,
            SysMemPitch: atlas.image.width() * 4, SysMemSlicePitch: 0,
        };
        let mut texture = None;
        self.device.CreateTexture2D(&desc, Some(&data), Some(&mut texture))?;
        let mut view = None;
        self.device.CreateShaderResourceView(&texture.unwrap(), None, Some(&mut view))?;
        self.atlas_view = view.unwrap();
        self.context.PSSetShaderResources(0, Some(&[Some(self.atlas_view.clone())]));
        eprintln!("[resources] Reloaded resource packs and DirectX 11 texture atlas.");
        Ok(())
    }
    unsafe fn resize(&mut self,w:u32,h:u32)->Result<()> {
        if w==0||h==0{return Ok(())}
        self.context.OMSetRenderTargets(None,None);
        // Release all references to the old swap-chain buffers before ResizeBuffers.
        self.rtv=None;
        self.depth=None;
        self._depth_tex=None;
        self.swap.ResizeBuffers(0,w,h,DXGI_FORMAT_UNKNOWN,DXGI_SWAP_CHAIN_FLAG(0))?;
        let back:ID3D11Texture2D=self.swap.GetBuffer(0)?;
        let mut r=None;self.device.CreateRenderTargetView(&back,None,Some(&mut r))?;self.rtv=r;
        let dd=D3D11_TEXTURE2D_DESC{Width:w,Height:h,MipLevels:1,ArraySize:1,Format:DXGI_FORMAT_D24_UNORM_S8_UINT,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Usage:D3D11_USAGE_DEFAULT,BindFlags:D3D11_BIND_DEPTH_STENCIL.0 as u32,CPUAccessFlags:0,MiscFlags:0};
        let mut tex=None;self.device.CreateTexture2D(&dd,None,Some(&mut tex))?;let tex=tex.unwrap();
        let mut d=None;self.device.CreateDepthStencilView(&tex,None,Some(&mut d))?;self.depth=d;
        self._depth_tex=Some(tex);
        self.width=w;self.height=h;
        let vp=D3D11_VIEWPORT{TopLeftX:0.0,TopLeftY:0.0,Width:w as f32,Height:h as f32,MinDepth:0.0,MaxDepth:1.0};
        self.context.RSSetViewports(Some(&[vp]));Ok(())
    }
    unsafe fn sync_world(&mut self,world:&World)->Result<()> {
        let mut live=std::collections::HashSet::new();
        for (key,vertices) in world.mesh_chunks() {
            live.insert(key);
            if vertices.is_empty(){self.world_buffers.remove(&key);continue;}
            let bytes=std::mem::size_of_val(vertices);
            let desc=D3D11_BUFFER_DESC{ByteWidth:bytes as u32,Usage:D3D11_USAGE_DEFAULT,BindFlags:D3D11_BIND_VERTEX_BUFFER.0 as u32,CPUAccessFlags:0,MiscFlags:0,StructureByteStride:0};
            let data=D3D11_SUBRESOURCE_DATA{pSysMem:vertices.as_ptr() as *const c_void,SysMemPitch:0,SysMemSlicePitch:0};
            let mut buffer=None;self.device.CreateBuffer(&desc,Some(&data),Some(&mut buffer))?;
            self.world_buffers.insert(key,(buffer.unwrap(),vertices.len() as u32));
        }
        self.world_buffers.retain(|key,_|live.contains(key));
        Ok(())
    }
    unsafe fn draw_lines(&self,vertices:&[Vertex],mvp:Mat4) {
        if vertices.is_empty(){return;}
        let cb=CameraBuffer{mvp:mvp.to_cols_array_2d()};
        self.context.UpdateSubresource(&self.constants,0,None,&cb as *const _ as *const c_void,0,0);
        let desc=D3D11_BUFFER_DESC{ByteWidth:std::mem::size_of_val(vertices) as u32,Usage:D3D11_USAGE_DEFAULT,BindFlags:D3D11_BIND_VERTEX_BUFFER.0 as u32,CPUAccessFlags:0,MiscFlags:0,StructureByteStride:0};
        let init=D3D11_SUBRESOURCE_DATA{pSysMem:vertices.as_ptr() as *const c_void,SysMemPitch:0,SysMemSlicePitch:0};
        let mut buffer=None;
        if self.device.CreateBuffer(&desc,Some(&init),Some(&mut buffer)).is_ok(){
            let buffers=[buffer];let stride=[std::mem::size_of::<Vertex>() as u32];let offset=[0u32];
            self.context.IASetVertexBuffers(0,1,Some(buffers.as_ptr()),Some(stride.as_ptr()),Some(offset.as_ptr()));
            self.context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINELIST);
            self.context.Draw(vertices.len() as u32,0);
            self.context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }
    }
    unsafe fn draw_entities(&mut self, engine:&entity_engine::EntityEngine, camera:Vec3) {
        let stride=[std::mem::size_of::<Vertex>() as u32]; let offset=[0u32];
        // Batch all visible entities of a kind into one transient vertex buffer.
        // This cuts D3D11 buffer creation/draw submissions from O(entity count) to O(mob kinds).
        let mut batches:HashMap<entity_engine::EntityKind,Vec<Vertex>>=HashMap::new();
        for e in &engine.entities {
            if e.position.distance_squared(camera)>64.0*64.0 {continue;}
            let Some(def)=engine.definitions.get(&e.kind) else {continue;};
            if !self.entity_textures.contains_key(&e.kind) {
                if let Some(bytes)=def.texture_bytes.as_ref() {
                    if let Ok(img)=image::load_from_memory(bytes) {
                        let img=img.to_rgba8();
                        let td=D3D11_TEXTURE2D_DESC{Width:img.width(),Height:img.height(),MipLevels:1,ArraySize:1,Format:DXGI_FORMAT_R8G8B8A8_UNORM,SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},Usage:D3D11_USAGE_DEFAULT,BindFlags:D3D11_BIND_SHADER_RESOURCE.0 as u32,CPUAccessFlags:0,MiscFlags:0};
                        let data=D3D11_SUBRESOURCE_DATA{pSysMem:img.as_raw().as_ptr() as *const c_void,SysMemPitch:img.width()*4,SysMemSlicePitch:0};
                        let mut tex=None;let mut view=None;
                        if self.device.CreateTexture2D(&td,Some(&data),Some(&mut tex)).is_ok(){if let Some(tex)=tex{if self.device.CreateShaderResourceView(&tex,None,Some(&mut view)).is_ok(){if let Some(view)=view{self.entity_textures.insert(e.kind,view);}}}}
                    }
                }
            }
            if !self.entity_textures.contains_key(&e.kind) {continue;}
            let vertices=batches.entry(e.kind).or_default();
            for cube in &def.model.render_cubes {
                let mut bone_matrix=Mat4::IDENTITY;let mut chain=Vec::new();let mut current=Some(cube.bone);
                for _ in 0..def.model.bones.len(){let Some(i)=current else{break;};let Some(b)=def.model.bones.get(i) else{break;};chain.push(b);current=b.parent;}
                for b in chain.into_iter().rev(){
                    let mut rot=b.rotation;
                    if let Some(r)=def.model.sample_bone_rotation("walk",&b.name,e.animation_time%1.0){rot=r;}
                    else if e.velocity.x*e.velocity.x+e.velocity.z*e.velocity.z>0.01 {let swing=(e.animation_time*7.0).sin()*28.0;if b.name.contains("left"){rot.x+=swing;}else if b.name.contains("right"){rot.x-=swing;}}
                    bone_matrix=bone_matrix*Mat4::from_translation(b.pivot)*Mat4::from_rotation_x(rot.x.to_radians())*Mat4::from_rotation_y(rot.y.to_radians())*Mat4::from_rotation_z(rot.z.to_radians())*Mat4::from_translation(-b.pivot);
                }
                let swell=if e.kind==entity_engine::EntityKind::Creeper {1.0+(e.fuse/1.5).clamp(0.0,1.0)*0.35}else{1.0};let transform=Mat4::from_translation(e.position)*Mat4::from_rotation_y(e.yaw)*Mat4::from_scale(Vec3::new(swell,1.0/swell.sqrt(),swell))*bone_matrix;
                let a=cube.origin;let b=a+cube.size;
                let p=[Vec3::new(a.x,a.y,a.z),Vec3::new(b.x,a.y,a.z),Vec3::new(b.x,b.y,a.z),Vec3::new(a.x,b.y,a.z),Vec3::new(a.x,a.y,b.z),Vec3::new(b.x,a.y,b.z),Vec3::new(b.x,b.y,b.z),Vec3::new(a.x,b.y,b.z)];
                let w=cube.size.x*16.0;let h=cube.size.y*16.0;let d=cube.size.z*16.0;let u=cube.uv[0];let v=cube.uv[1];let tw=cube.texture_size[0].max(1.0);let th=cube.texture_size[1].max(1.0);
                let faces=[([4,5,6,7],[u+d,v+d,w,h],1.0),([1,0,3,2],[u+d+w+d,v+d,w,h],0.8),([0,4,7,3],[u,v+d,d,h],0.85),([5,1,2,6],[u+d+w,v+d,d,h],0.85),([3,7,6,2],[u+d,v,w,d],1.0),([0,1,5,4],[u+d+w,v,w,d],0.65)];
                for (ids,rect,shade) in faces {let [x,y,ww,hh]=rect;let uv=[[x/tw,(y+hh)/th],[(x+ww)/tw,(y+hh)/th],[(x+ww)/tw,y/th],[x/tw,y/th]];for i in [0,1,2,0,2,3]{let q=transform.transform_point3(p[ids[i]]);vertices.push(Vertex{position:q.to_array(),color:[shade;3],uv:uv[i]});}}
            }
        }
        for (kind,vertices) in batches {
            if vertices.is_empty(){continue;}
            let Some(tex)=self.entity_textures.get(&kind) else{continue;};
            let bd=D3D11_BUFFER_DESC{ByteWidth:std::mem::size_of_val(vertices.as_slice()) as u32,Usage:D3D11_USAGE_DEFAULT,BindFlags:D3D11_BIND_VERTEX_BUFFER.0 as u32,CPUAccessFlags:0,MiscFlags:0,StructureByteStride:0};
            let data=D3D11_SUBRESOURCE_DATA{pSysMem:vertices.as_ptr() as *const c_void,SysMemPitch:0,SysMemSlicePitch:0};let mut buffer=None;
            if self.device.CreateBuffer(&bd,Some(&data),Some(&mut buffer)).is_ok(){if let Some(buffer)=buffer{let buffers=[Some(buffer)];self.context.IASetVertexBuffers(0,1,Some(buffers.as_ptr()),Some(stride.as_ptr()),Some(offset.as_ptr()));self.context.PSSetShaderResources(0,Some(&[Some(tex.clone())]));self.context.Draw(vertices.len() as u32,0);}}
        }
        self.context.PSSetShaderResources(0,Some(&[Some(self.atlas_view.clone())]));
    }
    unsafe fn draw(&mut self,engine:&entity_engine::EntityEngine,camera:&Camera,visible:&[(i32,i32)],_hit:Option<[i32;3]>) {
        let clear=[0.48,0.68,0.88,1.0];
        self.context.OMSetRenderTargets(Some(&[self.rtv.clone()]),self.depth.as_ref());
        self.context.ClearRenderTargetView(self.rtv.as_ref().unwrap(),&clear);
        self.context.ClearDepthStencilView(self.depth.as_ref().unwrap(),D3D11_CLEAR_DEPTH.0,1.0,0);
        let mvp=camera.view_projection(self.width as f32,self.height as f32);
        let data=CameraBuffer{mvp:mvp.to_cols_array_2d()};
        self.context.UpdateSubresource(&self.constants,0,None,&data as *const _ as *const c_void,0,0);
        self.context.VSSetShader(Some(&self.vs),None);self.context.PSSetShader(Some(&self.ps),None);
        self.context.VSSetConstantBuffers(0,Some(&[Some(self.constants.clone())]));
        self.context.IASetInputLayout(Some(&self.input_layout));
        self.context.PSSetShaderResources(0,Some(&[Some(self.atlas_view.clone())]));
        self.context.PSSetSamplers(0,Some(&[Some(self.atlas_sampler.clone())]));
        self.context.OMSetBlendState(&self.blend_state,Some(&[0.0;4]),u32::MAX);
        self.context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        let stride=[std::mem::size_of::<Vertex>() as u32];let offset=[0u32];
        for key in visible {
            if let Some((buffer,count))=self.world_buffers.get(key) {
                let buffers=[Some(buffer.clone())];
                self.context.IASetVertexBuffers(0,1,Some(buffers.as_ptr()),Some(stride.as_ptr()),Some(offset.as_ptr()));
                self.context.Draw(*count,0);
            }
        }
        self.draw_entities(engine,camera.position);
        if let Some(p)=_hit {
            let x=p[0] as f32;let y=p[1] as f32;let z=p[2] as f32;let e=0.003;
            let q=[Vec3::new(x-e,y-e,z-e),Vec3::new(x+1.0+e,y-e,z-e),Vec3::new(x+1.0+e,y+1.0+e,z-e),Vec3::new(x-e,y+1.0+e,z-e),Vec3::new(x-e,y-e,z+1.0+e),Vec3::new(x+1.0+e,y-e,z+1.0+e),Vec3::new(x+1.0+e,y+1.0+e,z+1.0+e),Vec3::new(x-e,y+1.0+e,z+1.0+e)];
            let edges=[0usize,1,1,2,2,3,3,0,4,5,5,6,6,7,7,4,0,4,1,5,2,6,3,7];
            let lines:Vec<Vertex>=edges.iter().map(|i|Vertex{position:q[*i].to_array(),color:[0.0,0.0,0.0],uv:[0.0,0.0]}).collect();
            self.draw_lines(&lines,camera.view_projection(self.width as f32,self.height as f32));
        }
        let cross=[Vertex{position:[-0.018,0.0,0.0],color:[0.0,0.0,0.0],uv:[0.0,0.0]},Vertex{position:[0.018,0.0,0.0],color:[0.0,0.0,0.0],uv:[0.0,0.0]},Vertex{position:[0.0,-0.032,0.0],color:[0.0,0.0,0.0],uv:[0.0,0.0]},Vertex{position:[0.0,0.032,0.0],color:[0.0,0.0,0.0],uv:[0.0,0.0]}];
        self.draw_lines(&cross,Mat4::IDENTITY);
        let _=self.swap.Present(1,DXGI_PRESENT(0));
    }
}
fn extract_frustum_planes(m:Mat4)->[[f32;4];6] {
    let c=m.to_cols_array_2d();
    let row=[ [c[0][0],c[1][0],c[2][0],c[3][0]],
              [c[0][1],c[1][1],c[2][1],c[3][1]],
              [c[0][2],c[1][2],c[2][2],c[3][2]],
              [c[0][3],c[1][3],c[2][3],c[3][3]] ];
    let mut planes=[[0.0;4];6];
    for i in 0..3 {for j in 0..4 {
        planes[i*2][j]=row[3][j]+row[i][j];
        planes[i*2+1][j]=row[3][j]-row[i][j];
    }}
    for p in &mut planes {let len=(p[0]*p[0]+p[1]*p[1]+p[2]*p[2]).sqrt();if len>0.0{for v in p{*v/=len;}}}
    planes
}
unsafe fn compile(src:&[u8],entry:&[u8],target:&[u8])->Result<ID3DBlob>{
    let mut code=None;let mut errors=None;
    D3DCompile(src.as_ptr() as _,src.len(),PCSTR::null(),None,None,PCSTR(entry.as_ptr()),PCSTR(target.as_ptr()),0,0,&mut code,Some(&mut errors as *mut _))?;
    Ok(code.unwrap())
}

fn main()->Result<()> {
    let resource_paths = resources::load_resource_paths();
    eprintln!("Resource configuration: {}", resource_paths.config_file.display());
    if let Some(root) = &resource_paths.prism_root {
        eprintln!("Prism Launcher detected: {}", root.display());
    } else {
        eprintln!("Prism Launcher was not detected; add resource folders to resource_paths.txt.");
    }
    for path in &resource_paths.directories {
        eprintln!("Resource folder: {}", path.display());
    }
    let mut resource_manager = resources::ResourceManager::load(&resource_paths);
    let stats = resource_manager.stats();
    let mut entities = entity_engine::EntityEngine::load(&resource_manager);
    eprintln!("[entities] loaded {} entity definitions", entities.definitions.len());
    let block_models = block_assets::BlockModelRegistry::load(&resource_manager, &[
        "grass_block", "dirt", "stone", "water", "sand", "snow", "oak_log",
        "oak_leaves", "coal_ore", "iron_ore", "gold_ore", "diamond_ore",
        "gravel", "bedrock", "cactus", "dandelion", "oak_slab", "oak_stairs",
        "oak_fence", "oak_door", "glass"
    ]);
    eprintln!("[block models] loaded {} blockstates, {} texture references, {} diagnostics",
        block_models.blocks.len(), block_models.texture_paths.len(), block_models.diagnostics.len());
    for message in block_models.diagnostics.iter().take(12) {
        eprintln!("[block models] {message}");
    }
    for message in resource_manager.diagnostics() { eprintln!("[resources] {message}"); }
    eprintln!("Resource manager: {} vanilla assets, {} resource-pack roots, {} ZIP packs",
        stats.vanilla_objects, stats.pack_roots, stats.zip_packs);

    let event_loop=EventLoop::new().expect("event loop");
    let window=WindowBuilder::new().with_title("Rust Voxel Engine - DX11 | WASD + Mouse | Chunks: 6")
        .with_inner_size(winit::dpi::LogicalSize::new(960.0,540.0)).build(&event_loop).expect("window");
    let hwnd=match window.window_handle().expect("window handle").as_raw(){
        RawWindowHandle::Win32(h)=>HWND(h.hwnd.get() as *mut c_void),
        _=>panic!("This renderer requires Windows"),
    };
    let size=window.inner_size();
    let mut renderer=unsafe{Renderer::new(hwnd,size.width.max(1),size.height.max(1),&resource_manager,&block_models)?};
    let mut camera=Camera::new();camera.position=Vec3::new(0.0,99.62,-8.0);let mut player=PlayerPhysics::default();let mut feet=Vec3::new(0.0,98.0,-8.0);let controller_settings=ControllerSettings{sensitivity:camera.sensitivity,..ControllerSettings::default()};let mut selected_block=Block::Dirt as u8;let seed=std::env::var("VOXEL_SEED").ok().and_then(|v|v.parse::<u32>().ok()).unwrap_or(0x51A7);let mut world=World::with_seed(6,seed);world.set_block_models(block_models.clone());world.set_save_dir("worlds/default");let _=world.update(camera.position.x,camera.position.z);unsafe{let _=renderer.sync_world(&world);};let mut last=Instant::now();let mut world_time=6000.0f64;
    event_loop.run(move |event,target|{
        target.set_control_flow(ControlFlow::Poll);
        match event {
            Event::WindowEvent{window_id,event} if window_id==window.id()=>match event {
                WindowEvent::CloseRequested=>{world.save_all();target.exit()},
                WindowEvent::Resized(s)=>unsafe{let _=renderer.resize(s.width,s.height);},
                WindowEvent::KeyboardInput{event:KeyEvent{physical_key:PhysicalKey::Code(code),state,..},..}=>{
                    let down=state==ElementState::Pressed;
                    match code {
                        KeyCode::KeyW=>camera.keys[0]=down,KeyCode::KeyS=>camera.keys[1]=down,
                        KeyCode::KeyA=>camera.keys[2]=down,KeyCode::KeyD=>camera.keys[3]=down,
                        KeyCode::Space=>camera.keys[6]=down,KeyCode::ShiftLeft|KeyCode::ShiftRight=>camera.keys[4]=down,KeyCode::ControlLeft|KeyCode::ControlRight=>camera.keys[5]=down,
                        KeyCode::Digit1 if down=>selected_block=Block::Grass as u8,KeyCode::Digit2 if down=>selected_block=Block::Dirt as u8,KeyCode::Digit3 if down=>selected_block=Block::Stone as u8,KeyCode::Digit4 if down=>selected_block=Block::Wood as u8,KeyCode::Digit5 if down=>selected_block=Block::Leaves as u8,
                        KeyCode::F5 if down=>{
                            match unsafe { renderer.reload_resources(&mut resource_manager, &mut world) } {
                                Ok(()) => eprintln!("[resources] Hot reload completed."),
                                Err(error) => eprintln!("[resources] Hot reload failed: {error}"),
                            }
                        },
                        KeyCode::Escape if down=>{camera.locked=false;let _=window.set_cursor_grab(CursorGrabMode::None);window.set_cursor_visible(true);},
                        _=>{}
                    }
                },
                WindowEvent::MouseInput{state:ElementState::Pressed,..} if !camera.locked=>{
                    camera.locked=window.set_cursor_grab(CursorGrabMode::Locked).or_else(|_|window.set_cursor_grab(CursorGrabMode::Confined)).is_ok();
                    if camera.locked{window.set_cursor_visible(false);}
                },
                WindowEvent::MouseInput{state:ElementState::Pressed,button,..} if camera.locked=>{
                    let entity_hit=if button==MouseButton::Left {entities.hit_test(camera.position,camera.forward(),5.0)} else {None};
                    if let Some(id)=entity_hit {entities.damage(id,4.0);} else if let Some(hit)=raycast(&world,camera.position,camera.forward(),5.0){
                        let changed=match button {
                            MouseButton::Left=>world.set_block(hit.block[0],hit.block[1],hit.block[2],Block::Air as u8),
                            MouseButton::Right=>{let p=hit.previous;let intersects=(p[0] as f32+1.0)>feet.x-player.half_width&&(p[0] as f32)<feet.x+player.half_width&&(p[1] as f32+1.0)>feet.y&&(p[1] as f32)<feet.y+player.height&&(p[2] as f32+1.0)>feet.z-player.half_width&&(p[2] as f32)<feet.z+player.half_width;if intersects{false}else{world.set_block(p[0],p[1],p[2],selected_block)}},
                            _=>false
                        };
                        if changed{unsafe{let _=renderer.sync_world(&world);}}
                    }
                },
                WindowEvent::RedrawRequested=>{
                    let now=Instant::now();let dt=(now-last).as_secs_f32().min(0.05);last=now;
                    world_time=(world_time+f64::from(dt.max(0.0))*20.0)%24000.0;let entity_events=entities.tick(&world,feet+Vec3::Y*1.0,world_time as u64,dt);
                    let mut explosion_changed=false;
                    for blast in &entity_events.explosions {
                        let r=blast.radius.ceil() as i32;let center=blast.position;
                        for y in (center.y.floor() as i32-r).max(1)..=(center.y.floor() as i32+r) {
                            for z in center.z.floor() as i32-r..=center.z.floor() as i32+r {
                                for x in center.x.floor() as i32-r..=center.x.floor() as i32+r {
                                    let p=Vec3::new(x as f32+0.5,y as f32+0.5,z as f32+0.5);
                                    if p.distance(center)<=blast.radius && world.block_at(x,y,z)!=Block::Air as u8 && world.block_at(x,y,z)!=Block::Bedrock as u8 {
                                        explosion_changed|=world.set_block(x,y,z,Block::Air as u8);
                                    }
                                }
                            }
                        }
                    }
                    if explosion_changed {unsafe{let _=renderer.sync_world(&world);}}
                    for drop in &entity_events.drops {eprintln!("[entities] drop {}x {} from entity {}",drop.count,drop.item,drop.entity_id);}
                    if entity_events.player_damage>0.0{player.health=(player.health-entity_events.player_damage).max(0.0);eprintln!("[entities] player took {:.1} damage; health {:.1}/20",entity_events.player_damage,player.health);}if entity_events.spawned>0{eprintln!("[entities] spawned {} mobs",entity_events.spawned);}let wish=camera.wish();let previous_feet=feet;let sprinting=camera.keys[4]&&!camera.keys[5]&&player.food>6;player.step_controller(&world,&mut feet,ControllerInput{forward:wish.z,strafe:wish.x,jump:camera.keys[6],sprint:sprinting,sneak:camera.keys[5]},controller_settings,dt);let horizontal_distance=Vec3::new(feet.x-previous_feet.x,0.0,feet.z-previous_feet.z).length();player.tick_survival(dt,horizontal_distance,sprinting);if player.last_fall_damage>0.0{eprintln!("[player] fall damage: {:.0}; health: {:.0}/20",player.last_fall_damage,player.health);}camera.position=feet+Vec3::Y*1.62;
                    if world.update(camera.position.x,camera.position.z){unsafe{let _=renderer.sync_world(&world);}}
                    let hit=raycast(&world,camera.position,camera.forward(),5.0).map(|h|h.block);
                    let vp=camera.view_projection(renderer.width as f32,renderer.height as f32);
                    let planes=extract_frustum_planes(vp);
                    let visible=world.visible_chunks(planes);
                    unsafe{renderer.draw(&entities,&camera,&visible,hit);}
                },
                _=>{}
            },
            Event::DeviceEvent{event:DeviceEvent::MouseMotion{delta},..} if camera.locked=>{
                camera.yaw+=(delta.0 as f32)*camera.sensitivity;camera.pitch-=(delta.1 as f32)*camera.sensitivity;
                camera.pitch=camera.pitch.clamp(-1.54,1.54);
            },
            Event::AboutToWait=>window.request_redraw(),
            _=>{}
        }
    }).expect("event loop failed");
    Ok(())
}
