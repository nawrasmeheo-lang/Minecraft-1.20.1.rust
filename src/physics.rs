//! Player AABB physics and voxel-grid ray casting.
use glam::Vec3;
use crate::world::{Block,World};

#[derive(Clone,Copy,Debug)]
pub struct Hit { pub block:[i32;3], pub previous:[i32;3], pub distance:f32 }
#[derive(Clone,Copy,Debug)]
pub struct PlayerPhysics {
    pub velocity:Vec3,
    pub grounded:bool,
    pub half_width:f32,
    pub height:f32,
}
impl Default for PlayerPhysics {
    fn default()->Self{Self{velocity:Vec3::ZERO,grounded:false,half_width:0.30,height:1.80}}
}
impl PlayerPhysics {
    pub fn jump(&mut self){if self.grounded{self.velocity.y=7.0;self.grounded=false;}}
    /// Axis-separated AABB movement; small substeps avoid tunnelling through voxel walls.
    pub fn step(&mut self,world:&World,pos:&mut Vec3,mut wish:Vec3,dt:f32){
        let dt=dt.clamp(0.0,0.05);
        wish.y=0.0;
        self.velocity.x=wish.x; self.velocity.z=wish.z;
        self.velocity.y=(self.velocity.y-20.0*dt).max(-32.0);
        let delta=self.velocity*dt;
        let steps=(delta.length()/0.20).ceil().max(1.0) as usize;
        let part=delta/steps as f32;
        self.grounded=false;
        for _ in 0..steps {
            for axis in 0..3 {
                let mut candidate=*pos;
                candidate[axis]+=part[axis];
                if collides(world,candidate,self.half_width,self.height){
                    if axis==1 && part.y<0.0 {self.grounded=true;}
                    self.velocity[axis]=0.0;
                }else{*pos=candidate;}
            }
        }
    }
}
fn collides(w:&World,p:Vec3,r:f32,h:f32)->bool{
    let min=Vec3::new(p.x-r,p.y,p.z-r);let max=Vec3::new(p.x+r,p.y+h,p.z+r);
    for y in min.y.floor() as i32..=max.y.floor() as i32 {
        for z in min.z.floor() as i32..=max.z.floor() as i32 {
            for x in min.x.floor() as i32..=max.x.floor() as i32 {
                if w.block_at(x,y,z)!=Block::Air as u8 && w.block_at(x,y,z)!=Block::Water as u8 {
                    return true;
                }
            }
        }
    } false
}
/// Amanatides-Woo grid traversal, maximum reach in world units.
pub fn raycast(world:&World,origin:Vec3,direction:Vec3,max_distance:f32)->Option<Hit>{
    let dir=direction.normalize_or_zero(); if dir.length_squared()<0.9{return None;}
    let mut cell=[origin.x.floor() as i32,origin.y.floor() as i32,origin.z.floor() as i32];
    let mut previous=cell;
    let step=[dir.x.signum() as i32,dir.y.signum() as i32,dir.z.signum() as i32];
    let inv=[if dir.x!=0.0{1.0/dir.x.abs()}else{f32::INFINITY},if dir.y!=0.0{1.0/dir.y.abs()}else{f32::INFINITY},if dir.z!=0.0{1.0/dir.z.abs()}else{f32::INFINITY}];
    let mut tmax=[
      if dir.x>0.0{((cell[0]+1) as f32-origin.x)/dir.x}else if dir.x<0.0{(origin.x-cell[0] as f32)/-dir.x}else{f32::INFINITY},
      if dir.y>0.0{((cell[1]+1) as f32-origin.y)/dir.y}else if dir.y<0.0{(origin.y-cell[1] as f32)/-dir.y}else{f32::INFINITY},
      if dir.z>0.0{((cell[2]+1) as f32-origin.z)/dir.z}else if dir.z<0.0{(origin.z-cell[2] as f32)/-dir.z}else{f32::INFINITY}];
    let mut distance=0.0;
    loop {
        let id=world.block_at(cell[0],cell[1],cell[2]);
        if id!=Block::Air as u8 && id!=Block::Water as u8{return Some(Hit{block:cell,previous,distance});}
        previous=cell;
        let axis=if tmax[0]<tmax[1] {if tmax[0]<tmax[2]{0}else{2}}else if tmax[1]<tmax[2]{1}else{2};
        distance=tmax[axis];if distance>max_distance{return None;}
        cell[axis]+=step[axis];tmax[axis]+=inv[axis];
    }
}
