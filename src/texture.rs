//! Runtime 16x16 block texture atlas. PNG files are discovered by filename.
use image::{imageops::FilterType, RgbaImage};
use std::{collections::BTreeMap, fs, path::Path};

pub const TILE: u32 = 16;
#[derive(Clone, Copy, Debug, PartialEq)]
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
    pub fn uv_by_filename(&self,name:&str)->Option<UvRect>{self.tiles.get(&name.to_ascii_lowercase()).copied()}
}

impl TextureAtlas {
    /// Packs every texture referenced by loaded vanilla/resource-pack block models.
    /// The logical resource path is the stable key used by model faces.
    pub fn from_model_registry(
        resources: &crate::resources::ResourceManager,
        models: &crate::block_assets::BlockModelRegistry,
    ) -> Result<Self, String> {
        let mut names: Vec<String> = models.texture_paths.iter().cloned().collect();
        names.sort();
        names.dedup();
        if names.is_empty() {
            return Err("No block model textures were resolved from Minecraft resources".into());
        }
        let count = names.len() as u32;
        let columns = (count as f32).sqrt().ceil() as u32;
        let rows = (count + columns - 1) / columns;
        let mut image = RgbaImage::new(columns * TILE, rows * TILE);
        let mut tiles = BTreeMap::new();
        for (index, logical) in names.iter().enumerate() {
            let source = resources.load_png(logical)
                .map_err(|e| format!("Cannot load model texture {logical}: {e}"))?;
            let tile = image::imageops::resize(&source, TILE, TILE, FilterType::Nearest);
            let x = (index as u32 % columns) * TILE;
            let y = (index as u32 / columns) * TILE;
            image::imageops::replace(&mut image, &tile, x as i64, y as i64);
            let w = image.width() as f32;
            let h = image.height() as f32;
            tiles.insert(logical.clone(), UvRect {
                min: [(x as f32 + 0.5) / w, (y as f32 + 0.5) / h],
                max: [(x as f32 + 15.5) / w, (y as f32 + 15.5) / h],
            });
        }
        Ok(Self { image, tiles, columns, rows })
    }

    pub fn uv(&self, logical_path: &str) -> Option<UvRect> {
        self.tiles.get(logical_path).copied()
    }
}

#[derive(Clone, Copy)]
pub struct BlockUv { pub min: [f32; 2], pub max: [f32; 2] }
pub fn block_uv_for(block: u8, side: usize) -> BlockUv {
    let tile = match block { 1 if side == 2 => 0.0, 1 => 1.0, 2 => 2.0, _ => 3.0 };
    BlockUv { min: [(tile * 16.0 + 0.5) / 64.0, 0.5 / 16.0],
              max: [(tile * 16.0 + 15.5) / 64.0, 15.5 / 16.0] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_resource_paths_are_exact_atlas_keys() {
        let rect = UvRect { min: [0.1, 0.2], max: [0.3, 0.4] };
        let mut tiles = BTreeMap::new();
        tiles.insert("assets/minecraft/textures/block/stone.png".to_string(), rect);
        let atlas = TextureAtlas {
            image: RgbaImage::new(TILE, TILE),
            tiles,
            columns: 1,
            rows: 1,
        };

        assert_eq!(
            atlas.uv("assets/minecraft/textures/block/stone.png"),
            Some(rect)
        );
        assert_eq!(atlas.uv("stone"), None);
    }

    #[test]
    fn legacy_filename_lookup_is_case_insensitive() {
        let rect = UvRect { min: [0.0, 0.0], max: [1.0, 1.0] };
        let mut tiles = BTreeMap::new();
        tiles.insert("stone".to_string(), rect);
        let atlas = TextureAtlas {
            image: RgbaImage::new(TILE, TILE),
            tiles,
            columns: 1,
            rows: 1,
        };

        assert_eq!(atlas.uv_by_filename("STONE"), Some(rect));
    }
}
