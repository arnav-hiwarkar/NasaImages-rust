use anyhow::Result;
use reqwest::Client;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct SearchResponse {
    pub collection: SearchCollection,
}

#[derive(Debug, Deserialize)]
pub struct SearchCollection {
    pub items: Vec<SearchItem>,
}

#[derive(Debug, Deserialize)]
pub struct SearchItem {
    pub data: Vec<SearchItemData>,
}

#[derive(Debug, Deserialize)]
pub struct SearchItemData {
    pub nasa_id: String,
    pub title: Option<String>,
    pub media_type: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AssetResponse {
    pub collection: AssetCollection,
}

#[derive(Debug, Deserialize)]
pub struct AssetCollection {
    pub items: Vec<AssetItem>,
}

#[derive(Debug, Deserialize)]
pub struct AssetItem {
    pub href: String,
}

#[derive(Debug, Clone)]
pub struct NasaImageMetadata {
    pub nasa_id: String,
    pub title: String,
}

/// Search NASA Images API for a given query and page.
pub async fn search_nasa(
    client: &Client,
    query: &str,
    page: u32,
) -> Result<Vec<NasaImageMetadata>> {
    let response = client
        .get("https://images-api.nasa.gov/search")
        .query(&[
            ("q", query),
            ("media_type", "image"),
            ("page", &page.to_string()),
        ])
        .send()
        .await?
        .error_for_status()?
        .json::<SearchResponse>()
        .await?;

    let mut results = Vec::new();
    for item in response.collection.items {
        if let Some(data) = item.data.into_iter().next() {
            if data.media_type.as_deref() == Some("image") {
                results.push(NasaImageMetadata {
                    nasa_id: data.nasa_id,
                    title: data.title.unwrap_or_else(|| "untitled".to_string()),
                });
            }
        }
    }
    Ok(results)
}

/// Fetch asset URLs for a given NASA ID.
pub async fn fetch_assets(client: &Client, nasa_id: &str) -> Result<Vec<String>> {
    let url = format!("https://images-api.nasa.gov/asset/{}", nasa_id);
    let response = client
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json::<AssetResponse>()
        .await?;

    let urls = response
        .collection
        .items
        .into_iter()
        .map(|item| item.href)
        .collect();
    Ok(urls)
}
