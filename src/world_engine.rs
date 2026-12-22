//! Memory-conscious chunked world engine: deterministic terrain, async generation,
//! greedy meshing, biome decoration, persistence and frustum tests.
use noise::{NoiseFn, Perlin};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
};

pub const CHUNK_W: i32 = 16;
pub const WORLD_H: i32 = 384;
const AREA: usize = 256;
const VOLUME: usize = AREA * WORLD_H as usize;
const SEA_LEVEL: i32 = 62;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Block {
    Air=0, Grass=1, Dirt=2, Stone=3, Water=4, Sand=5, Snow=6,
    Wood=7, Leaves=8, CoalOre=9, IronOre=10, GoldOre=11, DiamondOre=12,
    Gravel=13, Bedrock=14, Cactus=15, Flower=16,
}
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Vertex { pub position:[f32;3], pub color:[f32;3], pub uv:[f32;2] }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Biome { Plains, Forest, Desert, Mountains, Taiga, Ocean }
#[derive(Clone)]
pub struct Chunk { pub blocks: Vec<u8>, pub biome: Biome, pub dirty: bool }
impl Chunk {
    pub fn empty(biome:Biome)->Self { Self{blocks:vec![0;VOLUME],biome,dirty:true} }
    #[inline] pub fn get(&self,x:i32,y:i32,z:i32)->u8 {
        if !(0..16).contains(&x)||!(0..WORLD_H).contains(&y)||!(0..16).contains(&z){0}
        else{self.blocks[index(x,y,z)]}
    }
}
#[inline] fn index(x:i32,y:i32,z:i32)->usize { y as usize*AREA+z as usize*16+x as usize }
#[inline] fn solid(id:u8)->bool { id!=0 && id!=Block::Water as u8 && id!=Block::Leaves as u8 && id!=Block::Flower as u8 }
fn hash(seed:u32,x:i32,y:i32,z:i32)->u32 {
    let mut n=seed ^ (x as u32).wrapping_mul(0x9E3779B9) ^ (y as u32).wrapping_mul(0x85EBCA6B) ^ (z as u32).wrapping_mul(0xC2B2AE35);
    n^=n>>16;n=n.wrapping_mul(0x7FEB352D);n^=n>>15;n=n.wrapping_mul(0x846CA68B);n^(n>>16)
}
fn biome_at(seed:u32,n:&Perlin,x:i32,z:i32)->Biome {
    let t=n.get([x as f64/520.0+seed as f64*0.0001,z as f64/520.0]) as f32;
    let m=n.get([x as f64/310.0+71.0,z as f64/310.0-29.0]) as f32;
    if t < -0.48 {Biome::Ocean} else if m>0.48 {Biome::Mountains}
    else if t>0.48 {if m>0.05 {Biome::Taiga}else{Biome::Forest}}
    else if m < -0.48 {Biome::Desert} else {Biome::Plains}
}
fn terrain_height(n:&Perlin,b:Biome,x:i32,z:i32)->i32 {
    let a=n.get([x as f64/180.0,z as f64/180.0]) as f32;
    let d=n.get([x as f64/43.0+20.0,z as f64/43.0]) as f32;
    let r=n.get([x as f64/13.0,z as f64/13.0]) as f32;
    let base=match b {Biome::Ocean=>39.0,Biome::Desert=>69.0,Biome::Mountains=>111.0,Biome::Taiga=>76.0,_=>72.0};
    let amp=match b {Biome::Ocean=>9.0,Biome::Mountains=>70.0,_=>22.0};
    (base+a*amp+d*7.0+r*2.0).clamp(5.0,350.0) as i32
}
fn generate_chunk(cx:i32,cz:i32,seed:u32)->Chunk {
    let n=Perlin::new(seed); let mut c=Chunk::empty(biome_at(seed,&n,cx*16+8,cz*16+8));
    for z in 0..16 {for x in 0..16 {
        let wx=cx*16+x;let wz=cz*16+z;let b=biome_at(seed,&n,wx,wz);
        let mut h=terrain_height(&n,b,wx,wz);
        // Narrow, winding lowlands become river channels and fill to sea level.
        let river=n.get([wx as f64/235.0+37.0,wz as f64/235.0-19.0]) as f32;
        if b!=Biome::Ocean && river.abs()<0.026 {h=h.min(SEA_LEVEL-2);}
        for y in 0..=h {
            let cave=n.get([wx as f64/31.0,y as f64/24.0,wz as f64/31.0]);
            let cave2=n.get([wx as f64/17.0+91.0,y as f64/19.0,wz as f64/17.0]);
            let cave_open=y>5 && y<h-4 && cave>0.57 && cave2>0.05;
            let id=if y==0 {Block::Bedrock as u8}
                else if cave_open {Block::Air as u8}
                else if y==h {match b {Biome::Desert=>Block::Sand as u8,Biome::Mountains if h>245=>Block::Snow as u8,_=>Block::Grass as u8}}
                else if y>h-5 {match b {Biome::Desert=>Block::Sand as u8,_=>Block::Dirt as u8}}
                else {let ore=hash(seed,wx,y,wz)%10000;
                    if y<18 && ore<8 {Block::DiamondOre as u8}
                    else if y<42 && ore<36 {Block::GoldOre as u8}
                    else if y<96 && ore<130 {Block::IronOre as u8}
                    else if y<180 && ore<430 {Block::CoalOre as u8}
                    else {Block::Stone as u8}};
            c.blocks[index(x,y,z)]=id;
        }
        if h<SEA_LEVEL {for y in h+1..=SEA_LEVEL {c.blocks[index(x,y,z)]=Block::Water as u8;}}
        if h>SEA_LEVEL && matches!(b,Biome::Plains|Biome::Forest|Biome::Taiga) && hash(seed,wx,0,wz)%100<5 {
            let tree_h=4+(hash(seed,wx,1,wz)%3) as i32;
            for dy in 1..=tree_h {if h+dy<WORLD_H {c.blocks[index(x,h+dy,z)]=Block::Wood as u8;}}
            for dy in tree_h-1..=tree_h+2 {for dz in -2i32..=2 {for dx in -2i32..=2 {
                let xx=x+dx;let zz=z+dz;let yy=h+dy;
                if (0..16).contains(&xx)&&(0..16).contains(&zz)&&(0..WORLD_H).contains(&yy)&&dx*dx+dz*dz<=5&&c.blocks[index(xx,yy,zz)]==0 {
                    c.blocks[index(xx,yy,zz)]=Block::Leaves as u8;
                }
            }}}
        } else if b==Biome::Desert && hash(seed,wx,2,wz)%1000<7 {
            for dy in 1..=3 {if h+dy<WORLD_H {c.blocks[index(x,h+dy,z)]=Block::Cactus as u8;}}
        } else if b==Biome::Plains && hash(seed,wx,3,wz)%100<3 && h+1<WORLD_H {
            c.blocks[index(x,h+1,z)]=Block::Flower as u8;
        }
    }}
    c.dirty=true;c
}

fn block_color(id:u8,face:usize)->[f32;3] {
    let c=match id {1=>[0.32,0.68,0.22],2=>[0.48,0.31,0.17],3=>[0.48,0.49,0.51],4=>[0.16,0.38,0.78],5=>[0.78,0.70,0.43],6=>[0.90,0.93,0.98],7=>[0.38,0.23,0.10],8=>[0.20,0.52,0.16],9=>[0.25,0.25,0.25],10=>[0.72,0.55,0.40],11=>[0.92,0.72,0.20],12=>[0.15,0.82,0.85],13=>[0.52,0.50,0.46],14=>[0.20,0.20,0.20],15=>[0.15,0.58,0.22],16=>[0.95,0.35,0.48],_=>[1.0;3]};
    let k=match face {2=>1.0,3=>0.48,4|5=>0.72,_=>0.82};[c[0]*k,c[1]*k,c[2]*k]
}
#[derive(Clone,Copy,PartialEq,Eq)]
struct Cell { id:u8, face:u8 }
fn greedy_mesh(chunk:&Chunk,cx:i32,cz:i32,neighbors:&HashMap<(i32,i32),Chunk>)->Vec<Vertex> {
    let mut out=Vec::new();
    let block_at=|x:i32,y:i32,z:i32| -> u8 {
        if !(0..WORLD_H).contains(&y) { return 0; }
        let key=(x.div_euclid(16),z.div_euclid(16));
        neighbors.get(&key).map_or(0,|c|c.get(x.rem_euclid(16),y,z.rem_euclid(16)))
    };
    for axis in 0..3 {let u=(axis+1)%3;let v=(axis+2)%3;
        for sign in [-1i32,1] {for slice in 0..[16,16,WORLD_H][axis] {
            let width=[16,16,WORLD_H][u];let height=[16,16,WORLD_H][v];
            let mut mask=vec![None::<Cell>;(width*height) as usize];
            for j in 0..height {for i in 0..width {
                let mut p=[0i32;3];p[axis]=slice;p[u]=i;p[v]=j;
                let wx=cx*16+p[0];let wz=cz*16+p[2];let id=chunk.get(p[0],p[1],p[2]);
                if id==0 {continue;}
                let nid=block_at(wx+if axis==0{sign}else{0},p[1]+if axis==1{sign}else{0},wz+if axis==2{sign}else{0});
                let visible=if id==Block::Water as u8 {nid==0} else {!solid(nid)};
                if visible {mask[(j*width+i) as usize]=Some(Cell{id,face:(axis*2+(sign>0) as usize) as u8});}
            }}
            let mut j=0;
            while j<height {let mut i=0;
                while i<width {let Some(cell)=mask[(j*width+i) as usize] else{i+=1;continue;};
                    let mut w=1;while i+w<width&&mask[(j*width+i+w) as usize]==Some(cell){w+=1;}
                    let mut h=1; 'grow:while j+h<height {for k in 0..w {if mask[((j+h)*width+i+k) as usize]!=Some(cell){break 'grow;}}h+=1;}
                    for yy in j..j+h {for xx in i..i+w {mask[(yy*width+xx) as usize]=None;}}
                    let mut p=[0f32;3];p[axis]=slice as f32+if sign>0{1.0}else{0.0};p[u]=i as f32;p[v]=j as f32;
                    let mut du=[0f32;3];du[u]=w as f32;let mut dv=[0f32;3];dv[v]=h as f32;
                    let a=p;let b=[p[0]+du[0],p[1]+du[1],p[2]+du[2]];let c=[b[0]+dv[0],b[1]+dv[1],b[2]+dv[2]];let d=[p[0]+dv[0],p[1]+dv[1],p[2]+dv[2]];
                    let pts=if sign>0{[a,b,c,a,c,d]}else{[a,d,c,a,c,b]};
                    let color=block_color(cell.id,cell.face as usize);
                    for point in pts {out.push(Vertex{position:[point[0]+(cx*16) as f32,point[1],point[2]+(cz*16) as f32],color,uv:[0.0,0.0]});}
                    i+=w;
                }j+=1;
            }
        }}
    }
    out
}


fn block_model_name(id:u8)->Option<&'static str>{match id{
    1=>Some("grass_block"),2=>Some("dirt"),3=>Some("stone"),4=>Some("water"),5=>Some("sand"),6=>Some("snow"),
    7=>Some("oak_log"),8=>Some("oak_leaves"),9=>Some("coal_ore"),10=>Some("iron_ore"),11=>Some("gold_ore"),
    12=>Some("diamond_ore"),13=>Some("gravel"),14=>Some("bedrock"),15=>Some("cactus"),16=>Some("dandelion"),_=>None
}}
/// Model meshing is only safe when every non-air block in the chunk has a
/// resolved blockstate. Otherwise use the complete cube mesher for the chunk;
/// silently skipping an unknown block makes placed/saved blocks disappear.
fn model_registry_covers_chunk(chunk:&Chunk,registry:&crate::block_assets::BlockModelRegistry)->bool{
    let mut checked=HashSet::new();
    for &id in &chunk.blocks {
        if id==0 || !checked.insert(id) { continue; }
        let Some(name)=block_model_name(id) else { return false; };
        if !registry.blocks.get(name).is_some_and(|parts| !parts.is_empty()) { return false; }
    }
    true
}
fn model_mesh(chunk:&Chunk,cx:i32,cz:i32,neighbors:&HashMap<(i32,i32),Chunk>,registry:&crate::block_assets::BlockModelRegistry)->Vec<Vertex>{
    let mut out=Vec::new();
    let mut paths:Vec<_>=registry.texture_paths.iter().cloned().collect();paths.sort();paths.dedup();
    let columns=(paths.len() as f32).sqrt().ceil().max(1.0) as u32;
    let rows=(paths.len() as u32+columns-1)/columns;
    let uv_for=|path:&str|->Option<([f32;2],[f32;2])>{let i=paths.binary_search_by(|v|v.as_str().cmp(path)).ok()? as u32;let x=(i%columns)*16;let y=(i/columns)*16;Some(([(x as f32+0.5)/(columns*16) as f32,(y as f32+0.5)/(rows*16) as f32],[(x as f32+15.5)/(columns*16) as f32,(y as f32+15.5)/(rows*16) as f32]))};
    let block_at=|x:i32,y:i32,z:i32|->u8{if !(0..WORLD_H).contains(&y){return 0;}let key=(x.div_euclid(16),z.div_euclid(16));neighbors.get(&key).map_or(0,|c|c.get(x.rem_euclid(16),y,z.rem_euclid(16)))};
    for y in 0..WORLD_H {for z in 0..16 {for x in 0..16 {
        let id=chunk.get(x,y,z);if id==0{continue;}
        let Some(name)=block_model_name(id) else{continue;};
        let Some(parts)=registry.blocks.get(name) else{continue;};
        for part in parts {for element in &part.elements {for face in &element.faces {
            let axis=match face.direction.as_str(){"west"|"east"=>0,"down"|"up"=>1,"north"|"south"=>2,_=>continue};
            let positive=matches!(face.direction.as_str(),"east"|"up"|"south");
            let neighbor=block_at(cx*16+x+if axis==0{if positive{1}else{-1}}else{0},y+if axis==1{if positive{1}else{-1}}else{0},cz*16+z+if axis==2{if positive{1}else{-1}}else{0});
            if face.cullface.is_some() && solid(neighbor){continue;}
            let f=element.from;let t=element.to;
            let (a,b,c,d)=match face.direction.as_str(){
                "west"=>([f.x,f.y,f.z],[f.x,f.y,t.z],[f.x,t.y,t.z],[f.x,t.y,f.z]),
                "east"=>([t.x,f.y,t.z],[t.x,f.y,f.z],[t.x,t.y,f.z],[t.x,t.y,t.z]),
                "down"=>([f.x,f.y,t.z],[f.x,f.y,f.z],[t.x,f.y,f.z],[t.x,f.y,t.z]),
                "up"=>([f.x,t.y,f.z],[f.x,t.y,t.z],[t.x,t.y,t.z],[t.x,t.y,f.z]),
                "north"=>([t.x,f.y,f.z],[f.x,f.y,f.z],[f.x,t.y,f.z],[t.x,t.y,f.z]),
                "south"=>([f.x,f.y,t.z],[t.x,f.y,t.z],[t.x,t.y,t.z],[f.x,t.y,t.z]),_=>continue};
            let mut points=[a,b,c,d];
            for p in &mut points {
                let mut q=[p[0]-8.0,p[1]-8.0,p[2]-8.0];
                let turns=(part.y_rotation/90)%4;for _ in 0..turns{q=[-q[2],q[1],q[0]];}
                let xr=(part.x_rotation%360) as f32*std::f32::consts::PI/180.0;
                let (sn,cs)=xr.sin_cos();let yy=q[1]*cs-q[2]*sn;let zz=q[1]*sn+q[2]*cs;
                *p=[(q[0]+8.0)/16.0+x as f32+cx as f32*16.0,(yy+8.0)/16.0+y as f32,(zz+8.0)/16.0+z as f32+cz as f32*16.0];
            }
            let (uvmin,uvmax)=uv_for(&face.texture).unwrap_or(([0.0,0.0],[1.0,1.0]));
            let uv=face.uv.unwrap_or(crate::block_assets::Uv{u0:0.0,v0:0.0,u1:16.0,v1:16.0});
            let u0=uvmin[0]+(uv.u0/16.0)*(uvmax[0]-uvmin[0]);let u1=uvmin[0]+(uv.u1/16.0)*(uvmax[0]-uvmin[0]);
            let v0=uvmin[1]+(uv.v0/16.0)*(uvmax[1]-uvmin[1]);let v1=uvmin[1]+(uv.v1/16.0)*(uvmax[1]-uvmin[1]);
            let base_uvs=[[u0,v0],[u1,v0],[u1,v1],[u0,v1]];
            let shift=((face.rotation/90)%4) as usize;
            let uvs=std::array::from_fn::<_,4,_>(|i|base_uvs[(i+4-shift)%4]);
            let color=block_color(id,axis*2+positive as usize);
            let order=if positive{[0,1,2,0,2,3]}else{[0,3,2,0,2,1]};
            for index in order {let p=points[index];let uv=uvs[index];out.push(Vertex{position:p,color,uv});}
        }}}
    }}}
    out
}
struct Job {cx:i32,cz:i32,seed:u32}
struct MeshJob { key:(i32,i32), revision:u64, chunk:Chunk, neighbors:HashMap<(i32,i32),Chunk>, models:Option<Arc<crate::block_assets::BlockModelRegistry>> }
pub struct World {
    chunks:HashMap<(i32,i32),Chunk>, pending:HashSet<(i32,i32)>,
    tx:mpsc::Sender<Job>, rx:mpsc::Receiver<(i32,i32,u32,Chunk)>,
    mesh_tx:mpsc::Sender<MeshJob>, mesh_rx:mpsc::Receiver<((i32,i32),u64,Vec<Vertex>)>,
    mesh_pending:HashSet<(i32,i32)>, mesh_revision:HashMap<(i32,i32),u64>, chunk_meshes:HashMap<(i32,i32),Vec<Vertex>>, models:Option<Arc<crate::block_assets::BlockModelRegistry>>,
    pub view_distance:i32, pub vertices:Vec<Vertex>, pub seed:u32,
    save_dir:Option<PathBuf>, dirty:HashSet<(i32,i32)>, queue:VecDeque<(i32,i32)>,
}
impl World {
    pub fn new(view_distance:i32)->Self {Self::with_seed(view_distance,0x51A7)}
    pub fn with_seed(view_distance:i32,seed:u32)->Self {
        let (job_tx,job_rx)=mpsc::channel::<Job>();let (done_tx,done_rx)=mpsc::channel();
        let shared=Arc::new(Mutex::new(job_rx));
        // A single worker bounds peak memory and avoids contention on 4GB systems.
        let worker=shared.clone();thread::Builder::new().name("chunk-generator".into()).spawn(move||loop{
            let job=match worker.lock(){Ok(rx)=>rx.recv(),Err(_)=>return};
            let Ok(job)=job else{return};let chunk=generate_chunk(job.cx,job.cz,job.seed);
            if done_tx.send((job.cx,job.cz,job.seed,chunk)).is_err(){return;}
        }).expect("chunk worker");
        let (mesh_tx,mesh_jobs)=mpsc::channel::<MeshJob>();let (mesh_done,mesh_rx)=mpsc::channel();
        thread::Builder::new().name("chunk-mesher".into()).spawn(move||while let Ok(job)=mesh_jobs.recv(){
            let mesh=job.models.as_ref().filter(|models|model_registry_covers_chunk(&job.chunk,models)).map_or_else(||greedy_mesh(&job.chunk,job.key.0,job.key.1,&job.neighbors),|models|model_mesh(&job.chunk,job.key.0,job.key.1,&job.neighbors,models));
            if mesh_done.send((job.key,job.revision,mesh)).is_err(){break;}
        }).expect("mesh worker");
        Self{chunks:HashMap::new(),pending:HashSet::new(),tx:job_tx,rx:done_rx,mesh_tx,mesh_rx,mesh_pending:HashSet::new(),mesh_revision:HashMap::new(),chunk_meshes:HashMap::new(),models:None,view_distance:view_distance.clamp(2,6),vertices:Vec::new(),seed,save_dir:None,dirty:HashSet::new(),queue:VecDeque::new()}
    }
    pub fn set_save_dir<P:AsRef<Path>>(&mut self,p:P){self.save_dir=Some(p.as_ref().to_path_buf());}
    pub fn set_block_models(&mut self,models:crate::block_assets::BlockModelRegistry){self.models=Some(Arc::new(models));self.rebuild();}
    pub fn loaded_chunks(&self)->usize{self.chunks.len()}
    pub fn mesh_chunks(&self)->impl Iterator<Item=((i32,i32),&[Vertex])>{self.chunk_meshes.iter().map(|(k,v)|(*k,v.as_slice()))}
    pub fn biome_at(&self,x:i32,z:i32)->Biome{let n=Perlin::new(self.seed);biome_at(self.seed,&n,x,z)}
    pub fn block_at(&self,x:i32,y:i32,z:i32)->u8{
        if !(0..WORLD_H).contains(&y){return 0;}let cx=x.div_euclid(16);let cz=z.div_euclid(16);
        self.chunks.get(&(cx,cz)).map_or(0,|c|c.get(x.rem_euclid(16),y,z.rem_euclid(16)))
    }
    pub fn update(&mut self,px:f32,pz:f32)->bool {
        let cx=(px.floor() as i32).div_euclid(16);let cz=(pz.floor() as i32).div_euclid(16);let r=self.view_distance;
        let mut wanted=HashSet::new();
        for z in -r..=r {for x in -r..=r {if x*x+z*z<=r*r{wanted.insert((cx+x,cz+z));}}}
        let mut changed=false;
        // Persist and unload chunks outside the bounded working set.
        let gone:Vec<_>=self.chunks.keys().filter(|k|!wanted.contains(k)).copied().collect();
        for key in gone {if self.dirty.remove(&key){self.save_chunk(key);}self.chunks.remove(&key);self.chunk_meshes.remove(&key);self.mesh_pending.remove(&key);self.mesh_revision.remove(&key);changed=true;}
        self.queue=wanted.iter().filter(|k|!self.chunks.contains_key(k)&&!self.pending.contains(k)).copied().collect();
        self.queue.make_contiguous().sort_by_key(|(x,z)|(x-cx).pow(2)+(z-cz).pow(2));
        // Throttle requests: one new job per frame; generation itself is off-thread.
        if let Some((x,z))=self.queue.pop_front(){if self.pending.insert((x,z)){let _=self.tx.send(Job{cx:x,cz:z,seed:self.seed});}}
        while let Ok((x,z,job_seed,mut chunk))=self.rx.try_recv(){
            // A result from an older seed must never clear the pending marker
            // belonging to a newer request for the same chunk coordinates.
            if job_seed!=self.seed { continue; }
            self.pending.remove(&(x,z));
            if !wanted.contains(&(x,z)){continue;}
            if let Some(saved)=self.load_chunk((x,z)){chunk=saved;}
            self.chunks.insert((x,z),chunk);self.schedule_mesh_neighborhood((x,z));changed=true;
        }
        while let Ok((key,revision,mesh))=self.mesh_rx.try_recv(){self.mesh_pending.remove(&key);if self.chunks.contains_key(&key){if self.mesh_revision.get(&key).copied()==Some(revision){self.chunk_meshes.insert(key,mesh);self.rebuild_vertex_list();changed=true;}else{self.schedule_mesh(key);}}}
        changed
    }
    pub fn set_block(&mut self,x:i32,y:i32,z:i32,id:u8)->bool {
        if !(0..WORLD_H).contains(&y){return false;}let key=(x.div_euclid(16),z.div_euclid(16));
        let Some(c)=self.chunks.get_mut(&key) else{return false;};let slot=index(x.rem_euclid(16),y,z.rem_euclid(16));
        if c.blocks[slot]==id{return false;}c.blocks[slot]=id;c.dirty=true;self.dirty.insert(key);self.schedule_mesh_neighborhood(key);true
    }
    pub fn rebuild(&mut self){let keys:Vec<_>=self.chunks.keys().copied().collect();for key in keys{self.schedule_mesh(key);}}
    fn schedule_mesh_neighborhood(&mut self,key:(i32,i32)){
        for dz in -1..=1 {for dx in -1..=1 {
            let k=(key.0+dx,key.1+dz);if self.chunks.contains_key(&k){self.schedule_mesh(k);}
        }}
    }
    fn schedule_mesh(&mut self,key:(i32,i32)){
        let revision=self.mesh_revision.get(&key).copied().unwrap_or(0).wrapping_add(1);
        self.mesh_revision.insert(key,revision);
        if self.mesh_pending.contains(&key){return;}
        let Some(chunk)=self.chunks.get(&key).cloned() else{return;};
        let mut neighbors=HashMap::new();
        for dz in -1..=1 {for dx in -1..=1 {let k=(key.0+dx,key.1+dz);if let Some(c)=self.chunks.get(&k){neighbors.insert(k,c.clone());}}}
        if self.mesh_tx.send(MeshJob{key,revision,chunk,neighbors,models:self.models.clone()}).is_ok(){self.mesh_pending.insert(key);}
    }
    fn rebuild_vertex_list(&mut self){
        self.vertices.clear();
        let mut keys:Vec<_>=self.chunk_meshes.keys().copied().collect();keys.sort_unstable();
        for key in keys {if let Some(mesh)=self.chunk_meshes.get(&key){self.vertices.extend_from_slice(mesh);}}
    }
    fn chunk_path(&self,key:(i32,i32))->Option<PathBuf>{self.save_dir.as_ref().map(|p|p.join(format!("chunk_{}_{}.bin",key.0,key.1)))}
    fn save_chunk(&self,key:(i32,i32)){
        let (Some(path),Some(c))=(self.chunk_path(key),self.chunks.get(&key)) else{return;};
        if let Some(parent)=path.parent(){let _=fs::create_dir_all(parent);}
        if let Ok(mut f)=File::create(path){let _=f.write_all(b"VXCH1");let _=f.write_all(&self.seed.to_le_bytes());let _=f.write_all(&c.blocks);}
    }
    fn load_chunk(&self,key:(i32,i32))->Option<Chunk>{
        let mut f=File::open(self.chunk_path(key)?).ok()?;let mut magic=[0;5];f.read_exact(&mut magic).ok()?;
        if &magic!=b"VXCH1"{return None;}let mut seed=[0;4];f.read_exact(&mut seed).ok()?;if u32::from_le_bytes(seed)!=self.seed{return None;}
        let mut blocks=vec![0;VOLUME];f.read_exact(&mut blocks).ok()?;
        Some(Chunk{blocks,biome:Biome::Plains,dirty:false})
    }
    pub fn save_all(&mut self){let keys:Vec<_>=self.dirty.iter().copied().collect();for k in keys{self.save_chunk(k);}self.dirty.clear();}
    pub fn set_seed(&mut self,seed:u32){if self.seed!=seed{self.save_all();self.seed=seed;self.chunks.clear();self.pending.clear();self.dirty.clear();self.vertices.clear();self.chunk_meshes.clear();self.mesh_pending.clear();self.mesh_revision.clear();}}
    /// Conservative sphere-vs-AABB chunk visibility test; planes are [a,b,c,d].
    pub fn visible_chunks(&self,planes:[[f32;4];6])->Vec<(i32,i32)>{
        self.chunks.keys().copied().filter(|(cx,cz)|{
            let center=[*cx as f32*16.0+8.0,192.0,*cz as f32*16.0+8.0];
            let radius=(192.0f32*192.0+128.0*128.0).sqrt();
            planes.iter().all(|p|p[0]*center[0]+p[1]*center[1]+p[2]*center[2]+p[3]>=-radius)
        }).collect()
    }
}


#[cfg(test)]
mod model_coverage_tests {
    use super::*;
    #[test]
    fn missing_block_model_uses_safe_cube_fallback() {
        let mut chunk=Chunk::empty(Biome::Plains);
        chunk.blocks[index(0,10,0)]=Block::Stone as u8;
        chunk.blocks[index(1,10,0)]=200;
        let mut registry=crate::block_assets::BlockModelRegistry::default();
        registry.blocks.insert("stone".into(),Vec::new());
        assert!(!model_registry_covers_chunk(&chunk,&registry));
    }
    #[test]
    fn fully_registered_chunk_can_use_model_mesher() {
        let mut chunk=Chunk::empty(Biome::Plains);
        chunk.blocks[index(0,10,0)]=Block::Stone as u8;
        let mut registry=crate::block_assets::BlockModelRegistry::default();
        let face=crate::block_assets::ModelFace{direction:"up".into(),texture:"stone".into(),uv:None,rotation:0,cullface:None,tintindex:None};
        let part=crate::block_assets::ModelPart{model:"minecraft:block/stone".into(),x_rotation:0,y_rotation:0,uvlock:false,weight:1,
            elements:vec![crate::block_assets::ModelElement{from:crate::block_assets::Vec3{x:0.0,y:0.0,z:0.0},to:crate::block_assets::Vec3{x:16.0,y:16.0,z:16.0},faces:vec![face],rotation:None,shade:true}]};
        registry.blocks.insert("stone".into(),vec![part]);
        assert!(model_registry_covers_chunk(&chunk,&registry));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn world_height_is_384_and_chunk_storage_is_bounded() {
        let c=Chunk::empty(Biome::Plains);
        assert_eq!(c.blocks.len(),16*16*384);
        assert_eq!(WORLD_H,384);
    }
    #[test]
    fn generation_is_deterministic_for_a_seed() {
        let a=generate_chunk(-3,7,12345);
        let b=generate_chunk(-3,7,12345);
        assert_eq!(a.blocks,b.blocks);
        let other=generate_chunk(-3,7,54321);
        assert_ne!(a.blocks,other.blocks);
    }
    #[test]
    fn greedy_mesh_emits_geometry_for_solid_chunk() {
        let mut w=World::with_seed(2,1);
        let mut c=Chunk::empty(Biome::Plains);
        c.blocks[index(1,1,1)]=Block::Stone as u8;
        w.chunks.insert((0,0),c.clone());
        let neighbors=HashMap::from([((0,0),c.clone())]);
        let mesh=greedy_mesh(&c,0,0,&neighbors);
        assert_eq!(mesh.len(),36);
    }
    #[test]
    fn model_mesh_uses_model_faces_and_atlas_uvs() {
        let mut chunk=Chunk::empty(Biome::Plains);
        chunk.blocks[index(1,1,1)]=Block::Stone as u8;
        let texture="assets/minecraft/textures/block/stone.png".to_string();
        let faces=["west","east","down","up","north","south"].iter().map(|direction|crate::block_assets::ModelFace{
            direction:(*direction).to_string(),texture:texture.clone(),uv:None,rotation:0,cullface:None,tintindex:None
        }).collect();
        let part=crate::block_assets::ModelPart{model:"minecraft:block/stone".into(),x_rotation:0,y_rotation:0,uvlock:false,weight:1,
            elements:vec![crate::block_assets::ModelElement{from:crate::block_assets::Vec3{x:0.0,y:0.0,z:0.0},to:crate::block_assets::Vec3{x:16.0,y:16.0,z:16.0},faces,rotation:None,shade:true}]};
        let mut registry=crate::block_assets::BlockModelRegistry::default();
        registry.texture_paths.insert(texture.clone());registry.blocks.insert("stone".into(),vec![part]);
        let neighbors=HashMap::from([((0,0),chunk.clone())]);
        let mesh=model_mesh(&chunk,0,0,&neighbors,&registry);
        assert_eq!(mesh.len(),36);
        assert!(mesh.iter().any(|vertex|vertex.uv[0]>0.0||vertex.uv[1]>0.0));
    }

    #[test]
    fn chunk_save_round_trip_preserves_voxels() {
        let root=std::env::temp_dir().join(format!("voxel-world-test-{}",std::process::id()));
        let mut w=World::with_seed(2,77);
        w.set_save_dir(&root);
        let mut c=Chunk::empty(Biome::Forest);
        c.blocks[index(2,33,9)]=Block::DiamondOre as u8;
        w.chunks.insert((4,-2),c);
        w.dirty.insert((4,-2));
        w.save_all();
        let loaded=w.load_chunk((4,-2)).expect("saved chunk");
        assert_eq!(loaded.get(2,33,9),Block::DiamondOre as u8);
        let _=fs::remove_dir_all(root);
    }
}
