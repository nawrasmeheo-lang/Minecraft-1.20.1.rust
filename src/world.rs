use noise::{NoiseFn, Perlin};
use std::collections::{HashMap, HashSet};

pub const CHUNK_W: i32 = 16;
pub const WORLD_H: i32 = 128;
const AREA: usize = 16 * 16;
const VOLUME: usize = AREA * WORLD_H as usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Block { Air=0, Grass=1, Dirt=2, Stone=3, Water=4 }

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Vertex { pub position:[f32;3], pub color:[f32;3], pub uv:[f32;2] }

pub struct Chunk { pub blocks: Vec<u8> }
impl Chunk {
    pub fn generate(cx:i32, cz:i32, noise:&Perlin) -> Self {
        let mut blocks=vec![0u8;VOLUME];
        for z in 0..16 { for x in 0..16 {
            let wx=cx*16+x; let wz=cz*16+z;
            let broad=noise.get([wx as f64/110.0,wz as f64/110.0]) as f32;
            let detail=noise.get([wx as f64/27.0,wz as f64/27.0]) as f32;
            let height=(43.0+broad*15.0+detail*4.0).clamp(5.0,105.0) as i32;
            for y in 0..128 {
                let id=if y>height { if y<=48 {Block::Water as u8}else{Block::Air as u8} }
                    else if y==height {Block::Grass as u8}
                    else if y>=height-4 {Block::Dirt as u8}
                    else {Block::Stone as u8};
                blocks[index(x,y,z)]=id;
            }
        }}
        Self{blocks}
    }
    #[inline] pub fn get(&self,x:i32,y:i32,z:i32)->u8 {
        if x<0||x>=16||z<0||z>=16||y<0||y>=128 {0}
        else {self.blocks[index(x,y,z)]}
    }
}
#[inline] fn index(x:i32,y:i32,z:i32)->usize { (y as usize*AREA)+(z as usize*16)+x as usize }
fn solid(id:u8)->bool { id!=Block::Air as u8 && id!=Block::Water as u8 }
fn color(id:u8, side:usize)->[f32;3] {
    let base=match id {1=>[0.28,0.68,0.20],2=>[0.48,0.30,0.16],3=>[0.48,0.49,0.51],4=>[0.12,0.34,0.78],_=>[1.0;3]};
    let shade=if side==2 {1.0}else if side==3 {0.55}else{0.78};
    [base[0]*shade,base[1]*shade,base[2]*shade]
}

pub struct World {
    chunks:HashMap<(i32,i32),Chunk>,
    noise:Perlin,
    pub view_distance:i32,
    pub vertices:Vec<Vertex>,
}
impl World {
    pub fn new(view_distance:i32)->Self { Self{chunks:HashMap::new(),noise:Perlin::new(0x51A7),view_distance:view_distance.clamp(2,8),vertices:Vec::new()} }
    pub fn loaded_chunks(&self)->usize { self.chunks.len() }
    pub fn update(&mut self,px:f32,pz:f32)->bool {
        let cx=(px.floor() as i32).div_euclid(16); let cz=(pz.floor() as i32).div_euclid(16);
        let r=self.view_distance;
        let mut wanted=HashSet::new();
        for z in -r..=r { for x in -r..=r {
            if x*x+z*z<=r*r {wanted.insert((cx+x,cz+z));}
        }}
        let before=self.chunks.len();
        self.chunks.retain(|key,_|wanted.contains(key));
        let mut changed=self.chunks.len()!=before;
        for &(x,z) in &wanted {
            if !self.chunks.contains_key(&(x,z)) {
                self.chunks.insert((x,z),Chunk::generate(x,z,&self.noise));
                changed=true;
            }
        }
        if changed { self.rebuild_mesh(); }
        changed
    }
    pub fn block_at(&self,x:i32,y:i32,z:i32)->u8 {
        if y<0||y>=128{return 0}
        let cx=x.div_euclid(16);let cz=z.div_euclid(16);
        self.chunks.get(&(cx,cz)).map_or(0,|c|c.get(x.rem_euclid(16),y,z.rem_euclid(16)))
    }
    /// Mutates a loaded voxel and rebuilds the visible mesh immediately.
    pub fn set_block(&mut self,x:i32,y:i32,z:i32,id:u8)->bool {
        if y<0||y>=WORLD_H{return false;}
        let cx=x.div_euclid(16);let cz=z.div_euclid(16);
        let Some(chunk)=self.chunks.get_mut(&(cx,cz)) else{return false;};
        let lx=x.rem_euclid(16);let lz=z.rem_euclid(16);
        let slot=index(lx,y,lz);
        if chunk.blocks[slot]==id{return false;}
        chunk.blocks[slot]=id;
        self.rebuild_mesh();
        true
    }
    pub fn rebuild(&mut self){self.rebuild_mesh();}
    fn rebuild_mesh(&mut self) {
        // Drop the previous mesh allocation now; the renderer also replaces its old GPU buffer.\n        self.vertices=Vec::new();
        // Six faces; each is emitted only when its neighbour is non-solid.
        const FACES:[([[i32;3];4],[i32;3]);6]=[
          ([[[0,0,0],[0,1,0],[1,1,0],[1,0,0]][0],[[0,0,0],[0,1,0],[1,1,0],[1,0,0]][1],[[0,0,0],[0,1,0],[1,1,0],[1,0,0]][2],[[0,0,0],[0,1,0],[1,1,0],[1,0,0]][3]],[0,0,-1]),
          ([[[0,0,1],[1,0,1],[1,1,1],[0,1,1]][0],[[0,0,1],[1,0,1],[1,1,1],[0,1,1]][1],[[0,0,1],[1,0,1],[1,1,1],[0,1,1]][2],[[0,0,1],[1,0,1],[1,1,1],[0,1,1]][3]],[0,0,1]),
          ([[[0,1,0],[0,1,1],[1,1,1],[1,1,0]][0],[[0,1,0],[0,1,1],[1,1,1],[1,1,0]][1],[[0,1,0],[0,1,1],[1,1,1],[1,1,0]][2],[[0,1,0],[0,1,1],[1,1,1],[1,1,0]][3]],[0,1,0]),
          ([[[0,0,0],[1,0,0],[1,0,1],[0,0,1]][0],[[0,0,0],[1,0,0],[1,0,1],[0,0,1]][1],[[0,0,0],[1,0,0],[1,0,1],[0,0,1]][2],[[0,0,0],[1,0,0],[1,0,1],[0,0,1]][3]],[0,-1,0]),
          ([[[0,0,0],[0,0,1],[0,1,1],[0,1,0]][0],[[0,0,0],[0,0,1],[0,1,1],[0,1,0]][1],[[0,0,0],[0,0,1],[0,1,1],[0,1,0]][2],[[0,0,0],[0,0,1],[0,1,1],[0,1,0]][3]],[-1,0,0]),
          ([[[1,0,0],[1,1,0],[1,1,1],[1,0,1]][0],[[1,0,0],[1,1,0],[1,1,1],[1,0,1]][1],[[1,0,0],[1,1,0],[1,1,1],[1,0,1]][2],[[1,0,0],[1,1,0],[1,1,1],[1,0,1]][3]],[1,0,0])
        ];
        let keys:Vec<(i32,i32)>=self.chunks.keys().copied().collect();
        for (cx,cz) in keys { for y in 0..128 { for z in 0..16 { for x in 0..16 {
            let id=self.block_at(cx*16+x,y,cz*16+z); if id==0 {continue;}
            for (side,(corners,normal)) in FACES.iter().enumerate() {
                if side==3 {continue;} // no underside faces anywhere
                let neighbour=self.block_at(cx*16+x+normal[0],y+normal[1],cz*16+z+normal[2]);
                let visible=if id==Block::Water as u8 {neighbour==0} else {!solid(neighbour)};
                if !visible {continue;}
                let c=color(id,side);
                let atlas = crate::texture::block_uv_for(id, side);
                for i in [0usize,1,2,0,2,3] {
                    let p=corners[i];
                    let local=[if i==0||i==3{0.0}else{1.0},if i<2{1.0}else{0.0}];
                    self.vertices.push(Vertex{position:[(cx*16+x+p[0]) as f32,(y+p[1]) as f32,(cz*16+z+p[2]) as f32],color:c,uv:[atlas.min[0]+(atlas.max[0]-atlas.min[0])*local[0],atlas.min[1]+(atlas.max[1]-atlas.min[1])*local[1]]});
                }
            }
        }}}}
    }
}
