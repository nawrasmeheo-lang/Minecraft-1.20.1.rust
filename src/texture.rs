//! Runtime 16x16 block texture atlas. PNG files are discovered by filename.
use image::{imageops::FilterType, RgbaImage};
use std::{collections::BTreeMap, fs, path::Path};

pub const TILE: u32 = 16;
#[derive(Clone, Copy, Debug)]
pub struct UvRect { pub min: [f32;2], pub max: [f32;2] }
pub struct TextureAtlas {
    pub image: RgbaImage,
    pub tiles: BTreeMap<String, UvRect>,
    pub columns: u32,
    pub rows: u32,
}
impl TextureAtlas {
    /// Loads every PNG in assets/textures, sorted by filename for deterministic UVs.
    /// Non-16x16 files are resized with nearest-neighbour filtering.
    pub fn load<P: AsRef<Path>>(dir:P) -> Result<Self,String> {
        let mut paths:Vec<_>=fs::read_dir(dir).map_err(|e|e.to_string())?
            .filter_map(Result::ok).map(|e|e.path())
            .filter(|p|p.extension().and_then(|s|s.to_str()).map(|s|s.eq_ignore_ascii_case("png")).unwrap_or(false))
            .collect();
        paths.sort();
        if paths.is_empty(){return Err("assets/textures contains no PNG files".into());}
        let count=paths.len() as u32;
        let columns=(count as f32).sqrt().ceil() as u32;
        let rows=(count+columns-1)/columns;
        let mut image=RgbaImage::new(columns*TILE,rows*TILE);
        let mut tiles=BTreeMap::new();
        for (i,path) in paths.iter().enumerate(){
            let name=path.file_stem().and_then(|s|s.to_str()).ok_or("invalid texture filename")?.to_ascii_lowercase();
            let src=image::open(path).map_err(|e|format!("{}: {e}",path.display()))?;
            let tile=src.resize_exact(TILE,TILE,FilterType::Nearest).to_rgba8();
            let x=(i as u32%columns)*TILE; let y=(i as u32/columns)*TILE;
            image::imageops::replace(&mut image,&tile,x as i64,y as i64);
            // Half-texel inset prevents sampling neighbouring atlas tiles.
            let w=image.width() as f32; let h=image.height() as f32;
            tiles.insert(name,UvRect{min:[(x as f32+0.5)/w,(y as f32+0.5)/h],max:[(x as f32+15.5)/w,(y as f32+15.5)/h]});
        }
        Ok(Self{image,tiles,columns,rows})
    }
    pub fn uv(&self,name:&str)->Option<UvRect>{self.tiles.get(&name.to_ascii_lowercase()).copied()}
}

impl TextureAtlas {
    /// Builds the initial terrain atlas from vanilla Minecraft logical resource paths.
    pub fn from_resources(resources: &crate::resources::ResourceManager) -> Result<Self, String> {
        let requests = [
            ("minecraft/textures/block/grass_block_top.png", "grass_block", "top"),
            ("minecraft/textures/block/grass_block_side.png", "grass_block", "side"),
            ("minecraft/textures/block/dirt.png", "dirt", "all"),
            ("minecraft/textures/block/stone.png", "stone", "all"),
        ];
        let mut atlas_image = RgbaImage::new(TILE * 4, TILE);
        let mut tiles = BTreeMap::new();
        for (i, (name, block, face)) in requests.iter().enumerate() {
            let logical = resources.resolve_block_texture(block, face)
                .or_else(|_| Ok::<String, String>(format!("assets/{name}")))?;
            let source = resources.load_png(&logical)
                .map_err(|e| format!("Required block texture {block} ({face}) resolved to {logical}: {e}"))?;
            let tile = image::imageops::resize(&source, TILE, TILE, FilterType::Nearest);
            let x = i as u32 * TILE;
            image::imageops::replace(&mut atlas_image, &tile, x as i64, 0);
            let w = atlas_image.width() as f32;
            tiles.insert((*name).to_string(), UvRect {
                min: [(x as f32 + 0.5) / w, 0.5 / TILE as f32],
                max: [(x as f32 + 15.5) / w, 15.5 / TILE as f32],
            });
        }
        Ok(Self { image: atlas_image, tiles, columns: 4, rows: 1 })
    }
    pub fn block_uv(&self, block: u8, side: usize) -> UvRect {
        let key = match block {
            1 if side == 2 => "minecraft/textures/block/grass_block_top.png",
            1 => "minecraft/textures/block/grass_block_side.png",
            2 => "minecraft/textures/block/dirt.png",
            _ => "minecraft/textures/block/stone.png",
        };
        self.tiles.get(key).copied().unwrap_or(UvRect { min: [0.0, 0.0], max: [1.0, 1.0] })
    }
}

#[derive(Clone, Copy)]
pub struct BlockUv { pub min: [f32; 2], pub max: [f32; 2] }
pub fn block_uv_for(block: u8, side: usize) -> BlockUv {
    let tile = match block { 1 if side == 2 => 0.0, 1 => 1.0, 2 => 2.0, _ => 3.0 };
    BlockUv { min: [(tile * 16.0 + 0.5) / 64.0, 0.5 / 16.0],
              max: [(tile * 16.0 + 15.5) / 64.0, 15.5 / 16.0] }
}
