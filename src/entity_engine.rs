//! Resource-backed entity definitions, skeletal animation, AI, combat and spawning.
//! Vanilla entity textures are loaded from the active Minecraft resource stack. Vanilla
//! entity geometry is normally baked in Minecraft's Java code, so JSON/MIMODEL geometry
//! is used when supplied by a resource pack; no pretend vanilla geometry is generated.
use glam::Vec3;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntityKind { Zombie, Skeleton, Creeper, Spider, Cow, Pig, Sheep, Chicken }
impl EntityKind {
    pub const ALL:[Self;8]=[Self::Zombie,Self::Skeleton,Self::Creeper,Self::Spider,Self::Cow,Self::Pig,Self::Sheep,Self::Chicken];
    pub fn id(self)->&'static str { match self {Self::Zombie=>"zombie",Self::Skeleton=>"skeleton",Self::Creeper=>"creeper",Self::Spider=>"spider",Self::Cow=>"cow",Self::Pig=>"pig",Self::Sheep=>"sheep",Self::Chicken=>"chicken"} }
    pub fn hostile(self)->bool { matches!(self,Self::Zombie|Self::Skeleton|Self::Creeper|Self::Spider) }
    fn stats(self)->(f32,f32,f32) { match self {Self::Zombie=>(20.0,2.3,3.0),Self::Skeleton=>(20.0,2.5,3.0),Self::Creeper=>(20.0,2.5,18.0),Self::Spider=>(16.0,3.0,2.0),Self::Cow=>(10.0,2.0,0.0),Self::Pig=>(10.0,2.5,0.0),Self::Sheep=>(8.0,2.3,0.0),Self::Chicken=>(4.0,2.2,0.0)} }
}
#[derive(Clone, Debug)]
pub struct Bone { pub name:String, pub parent:Option<usize>, pub pivot:Vec3, pub rotation:Vec3 }
#[derive(Clone, Debug, Default)]
pub struct EntityModel { pub render_cubes:Vec<RenderCube>, pub source:String, pub texture:String, pub bones:Vec<Bone>, pub geometry:Vec<[Vec3;3]>, pub animations:HashMap<String,Vec<AnimationKey>> }
impl EntityModel {
    /// Linearly samples a named bone track; angles are expressed in degrees.
    pub fn sample_bone_rotation(&self, animation:&str, bone:&str, time:f32)->Option<Vec3> {
        let mut keys:Vec<_>=self.animations.get(animation)?.iter().filter(|k|k.bone.as_deref()==Some(bone)).collect();
        if keys.is_empty(){return self.bones.iter().find(|b|b.name==bone).map(|b|b.rotation);}
        keys.sort_by(|a,b|a.time.total_cmp(&b.time));
        if time<=keys[0].time{return Some(keys[0].rotation);}
        for pair in keys.windows(2){if time<=pair[1].time{let span=(pair[1].time-pair[0].time).max(f32::EPSILON);let t=((time-pair[0].time)/span).clamp(0.0,1.0);return Some(pair[0].rotation.lerp(pair[1].rotation,t));}}
        keys.last().map(|k|k.rotation)
    }
}
#[derive(Clone, Debug)]
pub struct AnimationKey { pub time:f32, pub bone:Option<String>, pub rotation:Vec3 }
#[derive(Clone, Debug)]
pub struct RenderCube { pub bone:usize, pub origin:Vec3, pub size:Vec3, pub uv:[f32;2], pub texture_size:[f32;2] }
pub trait MimodelAdapter { fn decode(&self, bytes:&[u8])->Result<EntityModel,String>; }
/// Text MIMODEL interchange: Bedrock-compatible geometry JSON exported by Blockbench.
pub struct JsonMimodelAdapter;
impl MimodelAdapter for JsonMimodelAdapter {
    fn decode(&self,bytes:&[u8])->Result<EntityModel,String>{
        let value:Value=serde_json::from_slice(bytes).map_err(|e|e.to_string())?;
        let model=parse_json_model("mimodel-json",&value);
        if model.render_cubes.is_empty(){return Err("No renderable cubes in MIMODEL JSON".into());}
        Ok(model)
    }
}

fn vec3(v:Option<&Value>, default:Vec3)->Vec3 {
    let Some(a)=v.and_then(Value::as_array) else{return default;};
    if a.len()<3{return default;} Vec3::new(a[0].as_f64().unwrap_or(0.0) as f32,a[1].as_f64().unwrap_or(0.0) as f32,a[2].as_f64().unwrap_or(0.0) as f32)
}
fn parse_json_model(id:&str, value:&Value)->EntityModel {
    let mut model=EntityModel{source:id.into(),..EntityModel::default()};
    let root=value.get("minecraft:geometry").and_then(Value::as_array).and_then(|a|a.first()).unwrap_or(value);
    let desc=root.get("description").unwrap_or(root);
    let tw=desc.get("texture_width").and_then(Value::as_f64).unwrap_or(64.0) as f32;
    let th=desc.get("texture_height").and_then(Value::as_f64).unwrap_or(32.0) as f32;
    if let Some(bones)=root.get("bones").and_then(Value::as_array) {
        for b in bones {
            let name=b.get("name").and_then(Value::as_str).unwrap_or("bone").to_string();
            let parent=b.get("parent").and_then(Value::as_str).and_then(|p|model.bones.iter().position(|x|x.name==p));
            let idx=model.bones.len();
            model.bones.push(Bone{name,parent,pivot:vec3(b.get("pivot"),Vec3::ZERO)/16.0,rotation:vec3(b.get("rotation"),Vec3::ZERO)});
            if let Some(cubes)=b.get("cubes").and_then(Value::as_array) { for c in cubes {
                let origin=vec3(c.get("origin"),Vec3::ZERO)/16.0;
                let size=vec3(c.get("size"),Vec3::ZERO)/16.0;
                let uv=c.get("uv").and_then(Value::as_array);
                let u=uv.and_then(|a|a.first()).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let v=uv.and_then(|a|a.get(1)).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                if size.min_element()>0.0 { model.render_cubes.push(RenderCube{bone:idx,origin,size,uv:[u,v],texture_size:[tw,th]}); }
            }}
        }
        return model;
    }
    if let Some(texture)=value.get("textures").and_then(|v|v.get("default")).and_then(Value::as_str){model.texture=texture.to_string();}
    if let Some(bones)=value.get("bones").and_then(Value::as_array) {
        for b in bones { let name=b.get("name").and_then(Value::as_str).unwrap_or("bone").to_string();
            let parent=b.get("parent").and_then(Value::as_str).and_then(|p|model.bones.iter().position(|x|x.name==p));
            model.bones.push(Bone{name,parent,pivot:vec3(b.get("pivot"),Vec3::ZERO),rotation:vec3(b.get("rotation"),Vec3::ZERO)});
        }
    }
    if let Some(elements)=value.get("elements").and_then(Value::as_array) {
        for e in elements {let from=vec3(e.get("from"),Vec3::ZERO)/16.0;let to=vec3(e.get("to"),Vec3::ONE*16.0)/16.0;
            let a=Vec3::new(from.x,from.y,from.z);let b=Vec3::new(to.x,from.y,from.z);let c=Vec3::new(to.x,to.y,to.z);let d=Vec3::new(from.x,to.y,to.z);
            model.geometry.extend([[a,b,c],[a,c,d],[b,Vec3::new(to.x,from.y,to.z),c]]);
        }
    }
    model
}
#[derive(Clone, Debug)]
/// A vanilla entity texture discovered directly from the selected Minecraft client JAR/resource stack.
/// This is an asset catalogue, not proof that Java's baked model geometry has been extracted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VanillaEntityTexture {
    pub id: String,
    pub path: String,
}

/// Enumerates every PNG below Minecraft's vanilla entity texture directory, including nested variants.
pub fn discover_vanilla_entity_textures(resources: &crate::resources::ResourceManager) -> Vec<VanillaEntityTexture> {
    resources.list_resources("assets/minecraft/textures/entity").unwrap_or_default()
        .into_iter()
        .filter(|path| path.to_ascii_lowercase().ends_with(".png"))
        .map(|path| {
            let relative = path.strip_prefix("assets/minecraft/textures/entity/").unwrap_or(&path);
            let id = relative.trim_end_matches(".png").replace('/', "_");
            VanillaEntityTexture { id, path }
        })
        .collect()
}

pub struct EntityDefinition { pub kind:EntityKind, pub model:EntityModel, pub texture_bytes:Option<Vec<u8>>, pub model_loaded:bool }
impl EntityDefinition {
    fn load(kind:EntityKind, resources:&crate::resources::ResourceManager, adapter:Option<&dyn MimodelAdapter>)->Self {
        let id=kind.id(); let mut model=EntityModel::default(); let mut model_loaded=false;
        let candidates=[format!("assets/minecraft/models/entity/{id}.json"),format!("assets/minecraft/entity/{id}.json"),format!("assets/minecraft/models/entity/{id}/model.json"),format!("assets/minecraft/geometry/{id}.geo.json"),format!("assets/minecraft/models/entity/{id}.geo.json")];
        for path in candidates {if let Ok(v)=resources.read_json(&path){let parsed=parse_json_model(&path,&v);if !parsed.render_cubes.is_empty() || !parsed.geometry.is_empty(){model=parsed;model_loaded=true;break;}}}
        if let Some(adapter)=adapter {
            for path in [format!("assets/minecraft/models/entity/{id}.mimodel"),format!("assets/minecraft/entity/{id}.mimodel")] {
                if let Ok(bytes)=resources.read(&path) {if let Ok(decoded)=adapter.decode(&bytes){model=decoded;model.source=path;model_loaded=true;break;}}
            }
        }
        let texture_candidates=match kind {
            EntityKind::Zombie=>vec!["textures/entity/zombie/zombie.png"],
            EntityKind::Skeleton=>vec!["textures/entity/skeleton/skeleton.png"],
            EntityKind::Creeper=>vec!["textures/entity/creeper/creeper.png"],
            EntityKind::Spider=>vec!["textures/entity/spider/spider.png"],
            EntityKind::Cow=>vec!["textures/entity/cow/cow.png"],
            EntityKind::Pig=>vec!["textures/entity/pig/pig.png"],
            EntityKind::Sheep=>vec!["textures/entity/sheep/sheep.png"],
            EntityKind::Chicken=>vec!["textures/entity/chicken.png"],
        };
        let mut texture_candidates:Vec<String>=texture_candidates.into_iter().map(|p|format!("assets/minecraft/{p}")).collect();
        if !model.texture.is_empty(){let path=if model.texture.starts_with("assets/"){model.texture.clone()}else{format!("assets/minecraft/{}",model.texture.trim_start_matches("minecraft:"))};texture_candidates.insert(0,path);}
        let mut texture_bytes=None;
        for path in texture_candidates {if let Ok(bytes)=resources.read(&path){model.texture=path.clone();texture_bytes=Some(bytes);break;}}
        if model.texture.is_empty(){model.texture=texture_candidates_for(id);}
        if let Ok(anim)=resources.read_json(&format!("assets/minecraft/animations/entity/{id}.json")) {
            if let Some(map)=anim.get("animations").and_then(Value::as_object){for (name,seq) in map {
                let mut keys=Vec::new();if let Some(frames)=seq.as_array(){for (i,f) in frames.iter().enumerate(){keys.push(AnimationKey{time:f.get("time").and_then(Value::as_f64).unwrap_or(i as f64) as f32,bone:f.get("bone").and_then(Value::as_str).map(str::to_string),rotation:vec3(f.get("rotation"),Vec3::ZERO)});}}
                model.animations.insert(name.clone(),keys);
            }}
        }
        Self{kind,model,texture_bytes,model_loaded}
    }
}
fn texture_candidates_for(id:&str)->String {format!("assets/minecraft/textures/entity/{id}.png")}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiState { Idle, Wander, Chase, Attack, Flee, Dead }
#[derive(Clone, Debug)]
pub struct Entity {
    pub id:u64, pub kind:EntityKind, pub position:Vec3, pub velocity:Vec3, pub yaw:f32,
    pub health:f32, pub max_health:f32, pub state:AiState, pub target:Option<Vec3>,
    pub age:f32, pub attack_cooldown:f32, pub fall_distance:f32, pub animation_time:f32,
    pub path:Vec<Vec3>, pub path_repath:f32, pub fuse:f32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct EntityDrop { pub entity_id:u64, pub position:Vec3, pub item:&'static str, pub count:u8 }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntityExplosion { pub position:Vec3, pub radius:f32 }
#[derive(Clone, Copy, Debug)]
pub struct ArrowProjectile { pub position:Vec3, pub velocity:Vec3, pub age:f32 }
#[derive(Clone, Debug, Default)]
pub struct EntityEvents { pub spawned:u32, pub killed:u32, pub player_damage:f32, pub drops:Vec<EntityDrop>, pub explosions:Vec<EntityExplosion> }

fn drop_for(e:&Entity)->Option<EntityDrop>{
    let roll=((e.id.wrapping_mul(1103515245).wrapping_add(12345)>>16)%3) as u8;
    let item=match e.kind{EntityKind::Zombie=>"rotten_flesh",EntityKind::Skeleton=>"bone",EntityKind::Creeper=>"gunpowder",EntityKind::Spider=>"string",EntityKind::Cow=>"beef",EntityKind::Pig=>"porkchop",EntityKind::Sheep=>"mutton",EntityKind::Chicken=>"chicken"};
    Some(EntityDrop{entity_id:e.id,position:e.position,item,count:1+roll})
}
fn path_stand_y(world:&crate::world::World,x:i32,z:i32,near:i32)->Option<i32>{
    for dy in [0,1,-1,2,-2]{let y=near+dy;if y<=1||y>=crate::world::WORLD_H-2{continue;}
        let solid=|yy|{let b=world.block_at(x,yy,z);b!=0&&b!=crate::world::Block::Water as u8};
        if solid(y-1)&&!solid(y)&&!solid(y+1){return Some(y);}
    }None
}
/// Bounded A* navigation on walkable voxel columns; capped to 512 expansions per mob.
fn find_path(world:&crate::world::World,start:Vec3,goal:Vec3,radius:i32)->Vec<Vec3>{
    use std::cmp::Reverse;use std::collections::BinaryHeap;
    let sx=start.x.floor() as i32;let sz=start.z.floor() as i32;let sy=start.y.floor() as i32;
    let gx=goal.x.floor() as i32;let gz=goal.z.floor() as i32;
    let Some(gy)=path_stand_y(world,gx,gz,goal.y.floor() as i32) else{return Vec::new();};
    let start=(sx,sy,sz);let finish=(gx,gy,gz);if start==finish{return Vec::new();}
    let mut open=BinaryHeap::new();let mut cost=HashMap::new();let mut parent=HashMap::new();
    open.push(Reverse((0i32,0i32,start)));cost.insert(start,0i32);let mut visited=0;
    while let Some(Reverse((_,g,node)))=open.pop(){if node==finish{let mut out=Vec::new();let mut at=node;while at!=start{out.push(Vec3::new(at.0 as f32+0.5,at.1 as f32,at.2 as f32+0.5));let Some(p)=parent.get(&at).copied()else{break;};at=p;}out.reverse();return out;}
        if cost.get(&node).copied()!=Some(g){continue;}visited+=1;if visited>512{break;}
        for (dx,dz) in [(1,0),(-1,0),(0,1),(0,-1)]{let x=node.0+dx;let z=node.2+dz;if (x-sx).abs()>radius||(z-sz).abs()>radius{continue;}
            let Some(y)=path_stand_y(world,x,z,node.1)else{continue;};let next=(x,y,z);let ng=g+if y==node.1{10}else{14};
            if ng<cost.get(&next).copied().unwrap_or(i32::MAX){cost.insert(next,ng);parent.insert(next,node);let h=((gx-x).abs()+(gz-z).abs())*10+(gy-y).abs()*4;open.push(Reverse((ng+h,ng,next)));}}
    }Vec::new()
}

pub struct EntityEngine { pub definitions:HashMap<EntityKind,EntityDefinition>, pub entities:Vec<Entity>, next_id:u64, spawn_clock:f32, pub max_entities:usize, pending_drops:Vec<EntityDrop>, pub arrows:Vec<ArrowProjectile> }
impl EntityEngine {
    pub fn load(resources:&crate::resources::ResourceManager)->Self {Self::load_with_adapter(resources,Some(&JsonMimodelAdapter))}
    pub fn load_with_adapter(resources:&crate::resources::ResourceManager,adapter:Option<&dyn MimodelAdapter>)->Self {
        let definitions=EntityKind::ALL.into_iter().map(|k|(k,EntityDefinition::load(k,resources,adapter))).collect();
        Self{definitions,entities:Vec::new(),next_id:1,spawn_clock:0.0,max_entities:48,pending_drops:Vec::new(),arrows:Vec::new()}
    }
    pub fn spawn(&mut self,kind:EntityKind,position:Vec3)->u64 {
        let (health,_,_)=kind.stats();let id=self.next_id;self.next_id+=1;
        self.entities.push(Entity{id,kind,position,velocity:Vec3::ZERO,yaw:0.0,health,max_health:health,state:AiState::Idle,target:None,age:0.0,attack_cooldown:0.0,fall_distance:0.0,animation_time:0.0,path:Vec::new(),path_repath:0.0,fuse:0.0});id
    }
    pub fn hit_test(&self, origin:Vec3, direction:Vec3, reach:f32)->Option<u64>{
        self.entities.iter().filter_map(|e|{let center=e.position+Vec3::Y*0.9;let t=(center-origin).dot(direction);if t<0.0||t>reach{return None;}let d=(origin+direction*t).distance(center);if d<0.75{Some((e.id,t))}else{None}}).min_by(|a,b|a.1.total_cmp(&b.1)).map(|x|x.0)
    }
    pub fn damage(&mut self,id:u64,amount:f32)->bool {
        if !amount.is_finite() || amount<=0.0{return false;}
        if let Some(e)=self.entities.iter_mut().find(|e|e.id==id && e.state!=AiState::Dead){e.health=(e.health-amount.max(0.0)).max(0.0);if e.health==0.0{e.state=AiState::Dead;let d=drop_for(e);if let Some(d)=d{self.pending_drops.push(d);}return true;}}false
    }
    pub fn tick(&mut self,world:&crate::world::World,player:Vec3,day_time:u64,dt:f32)->EntityEvents {
        let dt=if dt.is_finite(){dt.clamp(0.0,0.05)}else{0.0};let mut events=EntityEvents::default();events.drops=std::mem::take(&mut self.pending_drops);self.spawn_clock+=dt;
        if self.spawn_clock>=2.0 && self.entities.len()<self.max_entities {
            self.spawn_clock=0.0;let night=day_time%24000>=13000 && day_time%24000<23000;
            let mut spawned=0;
            for n in 0..8 {if self.entities.len()>=self.max_entities{break;}
                let seed=self.next_id.wrapping_add(n as u64);let angle=seed as f32*2.3999632;let radius=14.0+(seed%9) as f32;let x=player.x+angle.cos()*radius;let z=player.z+angle.sin()*radius;
                let ix=x.floor() as i32;let iz=z.floor() as i32;let mut y=crate::world::WORLD_H-2;
                while y>1 && world.block_at(ix,y,iz)==0 {y-=1;} if y<=1{continue;}
                let above=world.block_at(ix,y+1,iz);if above!=0{continue;}
                let biome=world.biome_at(ix,iz);
                let kind=if night {match n%4{0=>EntityKind::Zombie,1=>EntityKind::Skeleton,2=>EntityKind::Creeper,_=>EntityKind::Spider}}
                    else {match biome {
                        crate::world::Biome::Desert=>if n%2==0{EntityKind::Pig}else{EntityKind::Chicken},
                        crate::world::Biome::Forest|crate::world::Biome::Taiga=>if n%2==0{EntityKind::Cow}else{EntityKind::Sheep},
                        crate::world::Biome::Plains=>match n%4{0=>EntityKind::Cow,1=>EntityKind::Pig,2=>EntityKind::Sheep,_=>EntityKind::Chicken},
                        _=>if n%2==0{EntityKind::Chicken}else{EntityKind::Pig},
                    }};
                self.spawn(kind,Vec3::new(x,y as f32+1.02,z));spawned+=1;
            }events.spawned=spawned;
        }
        for e in &mut self.entities {if e.state==AiState::Dead{continue;}e.age+=dt;e.animation_time+=dt;e.attack_cooldown=(e.attack_cooldown-dt).max(0.0);
            let delta=player-e.position;let dist=delta.length();let (max_health,speed,damage)=e.kind.stats();let _=max_health;
            if e.kind.hostile() {if dist<16.0{e.target=Some(player);e.state=if dist<1.65{AiState::Attack}else{AiState::Chase};}else if e.state==AiState::Chase{e.target=None;e.state=AiState::Wander;}}
            else if dist<5.0 {e.state=AiState::Flee;e.target=Some(e.position-delta.normalize_or_zero()*8.0);}
            else if e.age>3.0 && (e.age as u32)%7==0 {e.state=AiState::Wander;e.target=Some(e.position+Vec3::new((e.id as f32).sin()*4.0,0.0,(e.id as f32).cos()*4.0));}
            if e.kind==EntityKind::Skeleton && dist>3.0 && dist<12.0 {
                e.state=AiState::Attack;e.velocity.x=0.0;e.velocity.z=0.0;
                e.yaw=(player.x-e.position.x).atan2(player.z-e.position.z);
                if e.attack_cooldown<=0.0 {
                    let origin=e.position+Vec3::Y*1.35;
                    let aim=player+Vec3::Y*0.55-origin;
                    self.arrows.push(ArrowProjectile{position:origin,velocity:aim.normalize_or_zero()*20.0+Vec3::Y*1.2,age:0.0});
                    e.attack_cooldown=2.5;
                }
                continue;
            }
            if e.kind==EntityKind::Creeper {
                if dist<3.0 {e.fuse=(e.fuse+dt).min(1.5);e.state=AiState::Attack;}
                else if dist>7.0 {e.fuse=(e.fuse-dt*2.0).max(0.0);if e.state==AiState::Attack{e.state=AiState::Chase;}}
                if e.fuse>=1.5 {
                    events.explosions.push(EntityExplosion{position:e.position,radius:3.0});
                    if dist<3.0 {events.player_damage+=49.0*(1.0-dist/3.0).max(0.0);}
                    e.state=AiState::Dead;e.health=0.0;events.killed+=1;
                    if let Some(d)=drop_for(e){events.drops.push(d);}continue;
                }
            }
            if e.state==AiState::Attack && dist>=1.8 {e.state=AiState::Chase;}
            if e.state==AiState::Attack && e.kind!=EntityKind::Creeper {if e.attack_cooldown<=0.0 && dist<1.8{events.player_damage+=damage;e.attack_cooldown=1.2;}continue;}
            if let Some(target)=e.target {
                e.path_repath=(e.path_repath-dt).max(0.0);
                if e.path_repath<=0.0 || e.path.is_empty(){e.path=find_path(world,e.position,target,12);e.path_repath=0.65;}
                while e.path.first().is_some_and(|p|Vec3::new(p.x-e.position.x,0.0,p.z-e.position.z).length()<0.45){e.path.remove(0);}
                if let Some(waypoint)=e.path.first().copied() {
                    let d=waypoint-e.position;let horizontal=Vec3::new(d.x,0.0,d.z);
                    if horizontal.length()>0.35{let dir=horizontal.normalize();e.velocity.x=dir.x*speed;e.velocity.z=dir.z*speed;e.yaw=dir.x.atan2(dir.z);}
                    else{e.velocity.x=0.0;e.velocity.z=0.0;}
                } else {e.velocity.x=0.0;e.velocity.z=0.0;e.target=None;}
            }
            else {e.velocity.x*=0.8;e.velocity.z*=0.8;}
            // Axis-separated voxel collision. Position is the centre of the feet.
            let solid=|p:Vec3| {let x=p.x.floor() as i32;let y=p.y.floor() as i32;let z=p.z.floor() as i32;let b=world.block_at(x,y,z);b!=0 && b!=crate::world::Block::Water as u8};
            let clear=|p:Vec3| {[-0.28,0.28].iter().all(|x|[-0.28,0.28].iter().all(|z|[0.02,0.9,1.75].iter().all(|y|!solid(p+Vec3::new(*x,*y,*z)))))};
            let grounded=!clear(e.position-Vec3::Y*0.06);
            if grounded {e.velocity.y=e.velocity.y.max(0.0);e.fall_distance=0.0;}else{e.velocity.y-=24.0*dt;}
            let mut next=e.position+Vec3::X*e.velocity.x*dt;
            if clear(next){e.position=next;}else if grounded && clear(next+Vec3::Y){e.position=next+Vec3::Y;e.velocity.y=0.0;}else{e.velocity.x=0.0;}
            next=e.position+Vec3::Z*e.velocity.z*dt;
            if clear(next){e.position=next;}else if grounded && clear(next+Vec3::Y){e.position=next+Vec3::Y;e.velocity.y=0.0;}else{e.velocity.z=0.0;}
            let dy=e.velocity.y*dt;let steps=((dy.abs()/0.1).ceil() as usize).max(1);let step=dy/steps as f32;
            for _ in 0..steps {next=e.position+Vec3::Y*step;if clear(next){e.position=next;if step<0.0{e.fall_distance-=step;}}else{if step<0.0 && e.fall_distance>3.0{e.health-=(e.fall_distance-3.0).floor();if e.health<=0.0{e.state=AiState::Dead;events.killed+=1;if let Some(d)=drop_for(e){events.drops.push(d);}}}e.fall_distance=0.0;e.velocity.y=0.0;break;}}
            if e.kind.hostile() && e.position.distance(player)<1.8 && e.attack_cooldown<=0.0{e.state=AiState::Attack;}
        }
        // Arrow physics and voxel collision. Projectiles are short-lived and bounded.
        for arrow in &mut self.arrows {
            arrow.age+=dt;arrow.velocity.y-=9.8*dt;
            let next=arrow.position+arrow.velocity*dt;
            let id=world.block_at(next.x.floor() as i32,next.y.floor() as i32,next.z.floor() as i32);
            if id!=crate::world::Block::Air as u8 && id!=crate::world::Block::Water as u8 {arrow.age=6.0;continue;}
            arrow.position=next;
            if arrow.position.distance(player)<0.55 {events.player_damage+=4.0;arrow.age=6.0;}
        }
        self.arrows.retain(|a|a.age<5.0);
        // Lightweight horizontal entity/entity separation; bounded by max_entities (48).
        for i in 0..self.entities.len() {
            for j in (i+1)..self.entities.len() {
                let delta=Vec3::new(self.entities[j].position.x-self.entities[i].position.x,0.0,self.entities[j].position.z-self.entities[i].position.z);
                let d2=delta.length_squared();
                if d2>0.0001 && d2<0.36 {
                    let push=delta.normalize()*((0.6-d2.sqrt())*0.5);
                    self.entities[i].position-=push;
                    self.entities[j].position+=push;
                }
            }
        }
        self.entities.retain(|e|e.state!=AiState::Dead);
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bedrock_geometry_builds_render_cubes() {
        let v=serde_json::json!({"minecraft:geometry":[{"description":{"texture_width":64,"texture_height":32},"bones":[{"name":"body","pivot":[0,8,0],"cubes":[{"origin":[-4,0,-2],"size":[8,12,4],"uv":[16,16]}]}]}]});
        let m=parse_json_model("test",&v);
        assert_eq!(m.render_cubes.len(),1);
        assert_eq!(m.render_cubes[0].bone,0);
        assert_eq!(m.render_cubes[0].uv,[16.0,16.0]);
    }
    #[test]
    fn entity_kinds_cover_requested_mobs() {
        assert_eq!(EntityKind::ALL.len(), 8);
        assert!(EntityKind::Zombie.hostile());
        assert!(!EntityKind::Cow.hostile());
    }
    #[test]
    fn damage_transitions_entity_to_dead() {
        let mut engine=EntityEngine{definitions:HashMap::new(),entities:Vec::new(),next_id:1,spawn_clock:0.0,max_entities:8,pending_drops:Vec::new(),arrows:Vec::new()};
        let id=engine.spawn(EntityKind::Chicken,Vec3::ZERO);
        assert!(!engine.damage(id,2.0));
        assert!(engine.damage(id,2.0));
        assert_eq!(engine.entities[0].state,AiState::Dead);
        assert_eq!(engine.pending_drops.len(),1);
        assert_eq!(engine.pending_drops[0].item,"chicken");
    }
}
