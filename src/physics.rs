//! Minecraft-style first-person player movement, voxel collision and block ray casting.
use glam::Vec3;
use crate::world::{Block,World};

#[derive(Clone,Copy,Debug)]
pub struct Hit { pub block:[i32;3], pub previous:[i32;3], pub distance:f32 }

#[derive(Clone,Copy,Debug)]
pub struct ControllerSettings {
    pub walk_speed:f32,
    pub sprint_multiplier:f32,
    pub sneak_multiplier:f32,
    pub ground_acceleration:f32,
    pub air_acceleration:f32,
    pub friction:f32,
    pub gravity:f32,
    pub jump_velocity:f32,
    pub swim_speed:f32,
    pub sensitivity:f32,
}
impl Default for ControllerSettings {
    fn default()->Self{Self{walk_speed:4.317,sprint_multiplier:1.30,sneak_multiplier:0.30,ground_acceleration:55.0,air_acceleration:12.0,friction:10.0,gravity:24.0,jump_velocity:8.0,swim_speed:2.2,sensitivity:0.002}}
}
#[derive(Clone,Copy,Debug,Default)]
pub struct ControllerInput { pub forward:f32,pub strafe:f32,pub jump:bool,pub sprint:bool,pub sneak:bool }

#[derive(Clone,Copy,Debug)]
pub struct PlayerPhysics {
    pub velocity:Vec3,
    pub grounded:bool,
    pub half_width:f32,
    pub height:f32,
    pub swimming:bool,
    pub health:f32,
    pub food:u8,
    pub saturation:f32,
    pub exhaustion:f32,
    pub survival_clock:f32,
    pub fall_distance:f32,
    pub last_fall_damage:f32,
}
impl Default for PlayerPhysics {
    fn default()->Self{Self{velocity:Vec3::ZERO,grounded:false,half_width:0.30,height:1.80,swimming:false,health:20.0,food:20,saturation:5.0,exhaustion:0.0,survival_clock:0.0,fall_distance:0.0,last_fall_damage:0.0}}
}
impl PlayerPhysics {
    pub fn jump(&mut self){if self.grounded{self.velocity.y=8.0;self.grounded=false;}}
    /// Applies survival-mode food, saturation, exhaustion and natural regeneration.
    /// Horizontal distance is measured in blocks; invalid frame data is ignored.
    pub fn tick_survival(&mut self,dt:f32,horizontal_distance:f32,sprinting:bool){
        let dt=if dt.is_finite(){dt.clamp(0.0,0.25)}else{0.0};
        let distance=if horizontal_distance.is_finite(){horizontal_distance.max(0.0)}else{0.0};
        self.exhaustion+=distance*if sprinting{0.1}else{0.01};
        while self.exhaustion>=4.0 { self.exhaustion-=4.0; if self.saturation>0.0 {self.saturation=(self.saturation-1.0).max(0.0);} else {self.food=self.food.saturating_sub(1);} }
        if self.food>=18 && self.health<20.0 {
            self.survival_clock+=dt;
            while self.survival_clock>=4.0 && self.health<20.0 {self.survival_clock-=4.0;self.health=(self.health+1.0).min(20.0);self.exhaustion+=6.0;}
        } else if self.food==0 && self.health>1.0 {
            self.survival_clock+=dt;
            while self.survival_clock>=4.0 && self.health>1.0 {self.survival_clock-=4.0;self.health=(self.health-1.0).max(1.0);}
        } else {self.survival_clock=0.0;}
    }

    /// Compatibility entry point for simple callers.
    pub fn step(&mut self,world:&World,pos:&mut Vec3,wish:Vec3,dt:f32){
        self.step_controller(world,pos,ControllerInput{forward:wish.z/4.317,strafe:wish.x/4.317,..Default::default()},ControllerSettings::default(),dt);
    }
    /// Smooth acceleration, friction, air control, swimming and axis-separated AABB collision.
    pub fn step_controller(&mut self,world:&World,pos:&mut Vec3,input:ControllerInput,settings:ControllerSettings,dt:f32){
        let dt=dt.clamp(0.0,0.05);
        self.last_fall_damage=0.0;
        self.swimming=intersects_water(world,*pos,self.half_width,self.height);
        let mut wish=Vec3::new(input.strafe,0.0,input.forward).clamp_length_max(1.0);
        let mut speed=settings.walk_speed;
        if input.sprint && !input.sneak {speed*=settings.sprint_multiplier;}
        if input.sneak {speed*=settings.sneak_multiplier;}
        if self.swimming {speed=settings.swim_speed;}
        wish*=speed;
        let accel=if self.grounded{settings.ground_acceleration}else{settings.air_acceleration};
        let target=Vec3::new(wish.x,0.0,wish.z);
        let horizontal=Vec3::new(self.velocity.x,0.0,self.velocity.z);
        let next=approach(horizontal,if target.length_squared()>0.0001{target}else{Vec3::ZERO},if target.length_squared()>0.0001{accel*dt}else{settings.friction*dt});
        self.velocity.x=next.x;self.velocity.z=next.z;
        if self.swimming {
            self.velocity.y=(self.velocity.y-settings.gravity*0.28*dt).max(-3.0);
            if input.jump {self.velocity.y=(self.velocity.y+14.0*dt).min(3.0);}
            if input.sneak {self.velocity.y=(self.velocity.y-14.0*dt).max(-3.0);}
        } else {
            if input.jump && self.grounded {self.velocity.y=settings.jump_velocity;self.grounded=false;}
            self.velocity.y=(self.velocity.y-settings.gravity*dt).max(-45.0);
        }
        let was_falling=self.velocity.y<0.0;
        let delta=self.velocity*dt;
        let steps=(delta.length()/0.18).ceil().max(1.0) as usize;
        let part=delta/steps as f32;
        let was_grounded=self.grounded;
        self.grounded=false;
        for _ in 0..steps {
            for axis in 0..3 {
                let mut candidate=*pos;candidate[axis]+=part[axis];
                if collides(world,candidate,self.half_width,self.height){
                    if axis==1 && part.y<0.0 {self.grounded=true;}
                    self.velocity[axis]=0.0;
                } else {*pos=candidate;}
            }
        }
        if was_falling && !self.grounded && !self.swimming {self.fall_distance+=(-delta.y).max(0.0);}
        if self.grounded {
            if !was_grounded && self.fall_distance>3.0 {
                self.last_fall_damage=(self.fall_distance-3.0).floor();
                self.health=(self.health-self.last_fall_damage).max(0.0);
            }
            self.fall_distance=0.0;
        } else if self.velocity.y>0.0 {self.fall_distance=0.0;}
    }
}
fn approach(current:Vec3,target:Vec3,max_delta:f32)->Vec3{let delta=target-current;let len=delta.length();if len<=max_delta||len==0.0{target}else{current+delta/len*max_delta}}
fn is_solid(id:u8)->bool{id!=Block::Air as u8&&id!=Block::Water as u8&&id!=Block::Flower as u8}
fn collides(w:&World,p:Vec3,r:f32,h:f32)->bool{
    let min=Vec3::new(p.x-r,p.y,p.z-r);let max=Vec3::new(p.x+r-0.0001,p.y+h-0.0001,p.z+r-0.0001);
    for y in min.y.floor() as i32..=max.y.floor() as i32 {for z in min.z.floor() as i32..=max.z.floor() as i32 {for x in min.x.floor() as i32..=max.x.floor() as i32 {
        if is_solid(w.block_at(x,y,z)){return true;}
    }}} false
}
fn intersects_water(w:&World,p:Vec3,r:f32,h:f32)->bool{
    let min=Vec3::new(p.x-r,p.y+0.1,p.z-r);let max=Vec3::new(p.x+r,p.y+h-0.1,p.z+r);
    for y in min.y.floor() as i32..=max.y.floor() as i32 {for z in min.z.floor() as i32..=max.z.floor() as i32 {for x in min.x.floor() as i32..=max.x.floor() as i32 {
        if w.block_at(x,y,z)==Block::Water as u8{return true;}
    }}} false
}
/// Amanatides-Woo grid traversal, maximum reach in world units.
pub fn raycast(world:&World,origin:Vec3,direction:Vec3,max_distance:f32)->Option<Hit>{
    let dir=direction.normalize_or_zero();if dir.length_squared()<0.9{return None;}
    let mut cell=[origin.x.floor() as i32,origin.y.floor() as i32,origin.z.floor() as i32];let mut previous=cell;
    let step=[dir.x.signum() as i32,dir.y.signum() as i32,dir.z.signum() as i32];
    let inv=[if dir.x!=0.0{1.0/dir.x.abs()}else{f32::INFINITY},if dir.y!=0.0{1.0/dir.y.abs()}else{f32::INFINITY},if dir.z!=0.0{1.0/dir.z.abs()}else{f32::INFINITY}];
    let mut tmax=[if dir.x>0.0{((cell[0]+1) as f32-origin.x)/dir.x}else if dir.x<0.0{(origin.x-cell[0] as f32)/-dir.x}else{f32::INFINITY},
      if dir.y>0.0{((cell[1]+1) as f32-origin.y)/dir.y}else if dir.y<0.0{(origin.y-cell[1] as f32)/-dir.y}else{f32::INFINITY},
      if dir.z>0.0{((cell[2]+1) as f32-origin.z)/dir.z}else if dir.z<0.0{(origin.z-cell[2] as f32)/-dir.z}else{f32::INFINITY}];
    let mut distance=0.0;
    loop{
        let id=world.block_at(cell[0],cell[1],cell[2]);
        if id!=Block::Air as u8&&id!=Block::Water as u8{return Some(Hit{block:cell,previous,distance});}
        previous=cell;
        let axis=if tmax[0]<tmax[1]{if tmax[0]<tmax[2]{0}else{2}}else if tmax[1]<tmax[2]{1}else{2};
        distance=tmax[axis];if distance>max_distance{return None;}cell[axis]+=step[axis];tmax[axis]+=inv[axis];
    }
}

#[cfg(test)]
mod survival_tests {
    use super::*;
    #[test] fn sprinting_consumes_saturation_before_food(){let mut p=PlayerPhysics::default();p.tick_survival(0.0,40.0,true);assert_eq!(p.saturation,4.0);assert_eq!(p.food,20);assert_eq!(p.exhaustion,0.0);}
    #[test] fn walking_exhaustion_reduces_food_after_saturation_is_empty(){let mut p=PlayerPhysics::default();p.saturation=0.0;p.tick_survival(0.0,400.0,false);assert_eq!(p.food,19);}
    #[test] fn regeneration_and_starvation_respect_health_limits(){let mut p=PlayerPhysics::default();p.health=18.0;p.tick_survival(4.0,0.0,false);assert_eq!(p.health,19.0);p.food=0;p.health=2.0;p.tick_survival(8.0,0.0,false);assert_eq!(p.health,1.0);}
    #[test] fn invalid_inputs_do_not_corrupt_survival_state(){let mut p=PlayerPhysics::default();p.tick_survival(f32::NAN,f32::INFINITY,true);assert_eq!(p.food,20);assert_eq!(p.saturation,5.0);assert_eq!(p.exhaustion,0.0);}
}
