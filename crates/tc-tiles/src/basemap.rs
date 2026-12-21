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

pub fn basemap_by_id(id: &str) -> &'static BasemapSpec {
    BASEMAPS
        .iter()
        .find(|b| b.id == id)
        .unwrap_or(&BASEMAPS[0])
}
