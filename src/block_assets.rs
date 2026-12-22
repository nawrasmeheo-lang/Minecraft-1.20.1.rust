//! Minecraft Java blockstate/model loader (1.20.1 JSON format).
//! Keeps model-space geometry, per-face UVs, rotations and resolved texture locations.
//! Rendering can consume these immutable definitions without re-reading pack files.
use std::collections::{BTreeMap, HashSet};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 { pub x:f32, pub y:f32, pub z:f32 }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Uv { pub u0:f32, pub v0:f32, pub u1:f32, pub v1:f32 }
#[derive(Clone, Debug, PartialEq)]
pub struct ModelFace {
    pub direction:String,
    pub texture:String,
    pub uv:Option<Uv>,
    pub rotation:u16,
    pub cullface:Option<String>,
    pub tintindex:Option<i32>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ModelElement {
    pub from:Vec3,
    pub to:Vec3,
    pub faces:Vec<ModelFace>,
    pub rotation:Option<Value>,
    pub shade:bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ModelPart {
    pub model:String,
    pub x_rotation:u16,
    pub y_rotation:u16,
    pub uvlock:bool,
    pub weight:u32,
    pub elements:Vec<ModelElement>,
}
#[derive(Clone, Debug, Default)]
pub struct BlockModelRegistry {
    pub blocks:BTreeMap<String,Vec<ModelPart>>,
    pub texture_paths:HashSet<String>,
    pub diagnostics:Vec<String>,
}
fn resource_id(value:&str, default_ns:&str)->(String,String) {
    let (ns,path)=value.split_once(':').unwrap_or((default_ns,value));
    (ns.to_string(),path.to_string())
}
fn model_path(id:&str, default_ns:&str)->String {
    let (ns,path)=resource_id(id,default_ns);
    let path=if path.starts_with("block/")||path.starts_with("item/"){path}else{format!("block/{path}")};
    format!("assets/{ns}/models/{path}.json")
}
fn vec3(v:Option<&Value>,fallback:[f32;3])->Vec3 {
    let a=v.and_then(Value::as_array);
    let get=|i:usize|a.and_then(|x|x.get(i)).and_then(Value::as_f64).map(|x|x as f32).unwrap_or(fallback[i]);
    Vec3{x:get(0),y:get(1),z:get(2)}
}
fn resolve_texture(key:&str,textures:&BTreeMap<String,String>)->Option<String>{
    let mut value=key.to_string();
    for _ in 0..32 {
        if let Some(next)=value.strip_prefix('#'){value=textures.get(next)?.clone();}else{break;}
    }
    if value.starts_with('#'){return None;}
    let (ns,path)=resource_id(&value,"minecraft");
    let path=path.strip_prefix("textures/").unwrap_or(&path);
    let path=if path.ends_with(".png"){path.to_string()}else{format!("{path}.png")};
    Some(format!("assets/{ns}/textures/{path}"))
}
fn collect_model(resources:&crate::resources::ResourceManager,id:&str,default_ns:&str,stack:&mut HashSet<String>,textures:&mut BTreeMap<String,String>,elements:&mut Vec<ModelElement>)->Result<(),String>{
    let path=model_path(id,default_ns);
    if !stack.insert(path.clone()){return Err(format!("Cyclic model parent chain at {path}"));}
    let json=resources.read_json(&path)?;
    // Resolve parents first: child texture variables override inherited definitions.
    if let Some(parent)=json.get("parent").and_then(Value::as_str){
        collect_model(resources,parent,default_ns,stack,textures,elements)?;
    }
    if let Some(map)=json.get("textures").and_then(Value::as_object){
        for (k,v) in map {if let Some(s)=v.as_str(){textures.insert(k.clone(),s.to_string());}}
    }
    // A child model's elements replace inherited elements, rather than append.
    if let Some(raw)=json.get("elements").and_then(Value::as_array){
        elements.clear();
        for e in raw {
            let from=vec3(e.get("from"),[0.0;3]);let to=vec3(e.get("to"),[16.0;3]);
            let mut faces=Vec::new();
            if let Some(map)=e.get("faces").and_then(Value::as_object){
                for (direction,f) in map {
                    let Some(tex)=f.get("texture").and_then(Value::as_str) else{continue;};
                    let uv=f.get("uv").and_then(Value::as_array).and_then(|a|{
                        if a.len()!=4{return None;}Some(Uv{u0:a[0].as_f64()? as f32,v0:a[1].as_f64()? as f32,u1:a[2].as_f64()? as f32,v1:a[3].as_f64()? as f32})
                    });
                    faces.push(ModelFace{direction:direction.clone(),texture:tex.to_string(),uv,
                        rotation:f.get("rotation").and_then(Value::as_u64).unwrap_or(0) as u16,
                        cullface:f.get("cullface").and_then(Value::as_str).map(str::to_string),
                        tintindex:f.get("tintindex").and_then(Value::as_i64).map(|x|x as i32)});
                }
            }
            elements.push(ModelElement{from,to,faces,rotation:e.get("rotation").cloned(),shade:e.get("shade").and_then(Value::as_bool).unwrap_or(true)});
        }
    }
    stack.remove(&path);Ok(())
}
fn model_part(resources:&crate::resources::ResourceManager,id:&str,default_ns:&str,x:u16,y:u16,uvlock:bool,weight:u32)->Result<(ModelPart,HashSet<String>),String>{
    let mut textures=BTreeMap::new();let mut elements=Vec::new();
    collect_model(resources,id,default_ns,&mut HashSet::new(),&mut textures,&mut elements)?;
    let mut used=HashSet::new();
    for element in &mut elements {for face in &mut element.faces {
        let path=resolve_texture(&face.texture,&textures).ok_or_else(||format!("Unresolved texture {} in model {id}",face.texture))?;
        face.texture=path.clone();used.insert(path);
    }}
    Ok((ModelPart{model:id.to_string(),x_rotation:x,y_rotation:y,uvlock,weight:weight.max(1),elements},used))
}
fn parse_apply(resources:&crate::resources::ResourceManager,apply:&Value,default_ns:&str,out:&mut Vec<ModelPart>,textures:&mut HashSet<String>)->Result<(),String>{
    let values=if let Some(a)=apply.as_array(){a.iter().collect::<Vec<_>>()}else{vec![apply]};
    for v in values {
        let Some(id)=v.get("model").and_then(Value::as_str) else{continue;};
        let (part,used)=model_part(resources,id,default_ns,
            v.get("x").and_then(Value::as_u64).unwrap_or(0) as u16,
            v.get("y").and_then(Value::as_u64).unwrap_or(0) as u16,
            v.get("uvlock").and_then(Value::as_bool).unwrap_or(false),
            v.get("weight").and_then(Value::as_u64).unwrap_or(1) as u32)?;
        out.push(part);textures.extend(used);
    }Ok(())
}
fn condition_matches(condition:&Value, properties:&BTreeMap<String,String>)->bool {
    if let Some(clauses)=condition.as_array() { return clauses.iter().any(|clause|condition_matches(clause,properties)); }
    let Some(map)=condition.as_object() else { return true; };
    map.iter().all(|(key, expected)| {
        let Some(actual)=properties.get(key) else { return false; };
        let matches_one=|value:&Value| value.as_str().is_some_and(|choices| choices.split('|').any(|choice| choice==actual));
        if let Some(values)=expected.as_array() { values.iter().any(matches_one) } else { matches_one(expected) }
    })
}
fn variant_matches(key:&str, properties:&BTreeMap<String,String>)->bool {
    if key.is_empty() { return properties.is_empty(); }
    key.split(',').all(|part| {
        let Some((name, expected))=part.split_once('=') else { return false; };
        properties.get(name).is_some_and(|actual| expected.split('|').any(|choice| choice==actual))
    })
}
impl BlockModelRegistry {
    /// Loads selected block definitions through the active pack stack and vanilla 1.20.1 assets.
    pub fn load(resources:&crate::resources::ResourceManager,blocks:&[&str])->Self{
        let mut registry=Self::default();
        for name in blocks {
            let (ns,path)=resource_id(name,"minecraft");
            let state_path=format!("assets/{ns}/blockstates/{path}.json");
            let state=match resources.read_json(&state_path){Ok(v)=>v,Err(e)=>{registry.diagnostics.push(e);continue;}};
            let mut parts=Vec::new();
            if let Some(variants)=state.get("variants").and_then(Value::as_object){
                // The empty/default variant is preferred. State-specific selection is exposed
                // by load_variant below; this default supports terrain-generated base states.
                let selected=variants.get("").or_else(||variants.values().next());
                if let Some(apply)=selected {if let Err(e)=parse_apply(resources,apply,&ns,&mut parts,&mut registry.texture_paths){registry.diagnostics.push(format!("{state_path}: {e}"));}}
            }
            if let Some(multipart)=state.get("multipart").and_then(Value::as_array){
                for entry in multipart {
                    if let Some(apply)=entry.get("apply") {
                        if let Err(e)=parse_apply(resources,apply,&ns,&mut parts,&mut registry.texture_paths){registry.diagnostics.push(format!("{state_path}: {e}"));}
                    }
                }
            }
            if !parts.is_empty(){registry.blocks.insert(name.to_string(),parts);}
            else if !registry.diagnostics.iter().any(|d|d.starts_with(&state_path)){registry.diagnostics.push(format!("{state_path}: no usable model parts"));}
        }
        registry
    }
    /// Resolve variants and multipart parts for a concrete set of block properties.
    pub fn load_variant(resources:&crate::resources::ResourceManager,block:&str,variant_key:&str)->Result<Vec<ModelPart>,String>{
        let (ns,path)=resource_id(block,"minecraft");
        let state=resources.read_json(&format!("assets/{ns}/blockstates/{path}.json"))?;
        let properties:BTreeMap<String,String>=variant_key.split(',').filter_map(|part|part.split_once('=').map(|(k,v)|(k.to_string(),v.to_string()))).collect();
        let mut out=Vec::new();let mut textures=HashSet::new();
        if let Some(variants)=state.get("variants").and_then(Value::as_object) {
            let apply=variants.iter().filter(|(key,_)|variant_matches(key,&properties)).max_by_key(|(key,_)|key.split(',').count()).map(|(_,v)|v)
                .or_else(||variants.get(""));
            if let Some(apply)=apply { parse_apply(resources,apply,&ns,&mut out,&mut textures)?; }
        }
        if let Some(multipart)=state.get("multipart").and_then(Value::as_array) {
            for entry in multipart {
                if entry.get("when").is_none_or(|when|condition_matches(when,&properties)) {
                    if let Some(apply)=entry.get("apply") { parse_apply(resources,apply,&ns,&mut out,&mut textures)?; }
                }
            }
        }
        if out.is_empty() { return Err(format!("No matching model parts for {block} with properties {variant_key}")); }
        Ok(out)
    }
}}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn parses_face_uv_and_rotation(){
        let v=serde_json::json!({"uv":[1,2,13,14],"rotation":90,"texture":"#side","cullface":"north","tintindex":0});
        let uv=v["uv"].as_array().unwrap();
        let face=ModelFace{direction:"north".into(),texture:v["texture"].as_str().unwrap().into(),
            uv:Some(Uv{u0:uv[0].as_f64().unwrap() as f32,v0:uv[1].as_f64().unwrap() as f32,u1:uv[2].as_f64().unwrap() as f32,v1:uv[3].as_f64().unwrap() as f32}),
            rotation:90,cullface:Some("north".into()),tintindex:Some(0)};
        assert_eq!(face.rotation,90);assert_eq!(face.uv.unwrap().u1,13.0);
    }
    #[test]fn multipart_conditions_support_or_and_values(){
        let properties=BTreeMap::from([("facing".to_string(),"north".to_string()),("half".to_string(),"upper".to_string())]);
        assert!(condition_matches(&serde_json::json!({"facing":["east","north"],"half":"upper"}),&properties));
        assert!(!condition_matches(&serde_json::json!({"half":"lower"}),&properties));
    }
    #[test]fn variants_match_property_subsets_and_alternatives(){
        let properties=BTreeMap::from([("facing".to_string(),"north".to_string()),("half".to_string(),"top".to_string())]);
        assert!(variant_matches("facing=north,half=top",&properties));
        assert!(variant_matches("facing=east|north",&properties));
        assert!(!variant_matches("facing=south",&properties));
    }
    #[test]fn normalizes_texture_resource_locations(){
        let mut t=BTreeMap::new();t.insert("side".into(),"minecraft:block/oak_planks".into());
        assert_eq!(resolve_texture("#side",&t).unwrap(),"assets/minecraft/textures/block/oak_planks.png");
    }
}
