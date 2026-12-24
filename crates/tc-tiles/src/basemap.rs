#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BasemapSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub url_template: &'static str,
    pub max_zoom: u8,
    pub attribution: &'static str,
}

pub const BASEMAPS: &[BasemapSpec] = &[
    BasemapSpec {
        id: "esri_world_imagery",
        name: "Esri Satellite",
        url_template: "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}",
        max_zoom: 18,
        attribution: "Imagery © Esri, Maxar, Earthstar Geographics",
    },
    BasemapSpec {
        id: "osm_standard",
        name: "OpenStreetMap",
        url_template: "https://tile.openstreetmap.org/{z}/{x}/{y}.png",
        max_zoom: 19,
        attribution: "© OpenStreetMap contributors",
    },
    BasemapSpec {
        id: "carto_dark",
        name: "Editorial Dark",
        url_template: "https://basemaps.cartocdn.com/dark_all/{z}/{x}/{y}.png",
        max_zoom: 19,
        attribution: "© OpenStreetMap contributors © CARTO",
    },
    BasemapSpec {
        id: "carto_light",
        name: "Editorial Light",
        url_template: "https://basemaps.cartocdn.com/light_all/{z}/{x}/{y}.png",
        max_zoom: 19,
        attribution: "© OpenStreetMap contributors © CARTO",
    },
];

pub const TERRARIUM_ELEVATION: BasemapSpec = BasemapSpec {
    id: "aws_terrarium",
    name: "AWS Terrarium Elevation",
    url_template: "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png",
    max_zoom: 15,
    attribution: "Elevation © Mapzen / AWS Open Data",
};

/// Decode AWS Terrarium RGB pixel into elevation meters above sea level (clamped >= 0.0 m).
#[inline]
pub fn decode_terrarium_meters(r: u8, g: u8, b: u8) -> f32 {
    let m = (r as f32 * 256.0 + g as f32 + b as f32 / 256.0) - 32768.0;
    m.max(0.0)
}

/// Select DEM tile zoom for a visual basemap zoom level (capped <= 14, 1 level coarser for z >= 2).
#[inline]
pub fn dem_zoom_for_visual(z_visual: u8) -> u8 {
    if z_visual <= 1 {
        z_visual
    } else {
        (z_visual - 1).min(14)
    }
}

pub fn basemap_by_id(id: &str) -> &'static BasemapSpec {
    BASEMAPS
        .iter()
        .find(|b| b.id == id)
        .unwrap_or(&BASEMAPS[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrarium_decoder_bounds_and_not_in_visual_basemaps() {
        assert!(BASEMAPS.iter().all(|b| b.id != TERRARIUM_ELEVATION.id));
        assert_eq!(TERRARIUM_ELEVATION.id, "aws_terrarium");
        assert_eq!(TERRARIUM_ELEVATION.max_zoom, 15);

        assert!((decode_terrarium_meters(128, 0, 0) - 0.0).abs() < 1e-4);
        assert!((decode_terrarium_meters(162, 144, 0) - 8848.0).abs() < 1e-2);
        assert_eq!(decode_terrarium_meters(100, 0, 0), 0.0);
        assert_eq!(decode_terrarium_meters(0, 0, 0), 0.0);

        assert_eq!(dem_zoom_for_visual(0), 0);
        assert_eq!(dem_zoom_for_visual(1), 1);
        assert_eq!(dem_zoom_for_visual(2), 1);
        assert_eq!(dem_zoom_for_visual(10), 9);
        assert_eq!(dem_zoom_for_visual(15), 14);
        assert_eq!(dem_zoom_for_visual(19), 14);
    }
}
