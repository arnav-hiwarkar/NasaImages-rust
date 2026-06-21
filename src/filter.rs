/// Filter and rank asset URLs according to priority:
/// ~orig, ~large, ~medium. Skip ~small, ~thumb, and others entirely.
pub fn get_ranked_candidates(urls: &[String]) -> Vec<String> {
    let mut candidates = Vec::new();
    for url in urls {
        if url.contains("~orig") {
            candidates.push((0, url.clone()));
        } else if url.contains("~large") {
            candidates.push((1, url.clone()));
        } else if url.contains("~medium") {
            candidates.push((2, url.clone()));
        }
    }
    // Sort by rank ascending (0 is highest priority/best quality)
    candidates.sort_by_key(|(rank, _)| *rank);
    candidates.into_iter().map(|(_, url)| url).collect()
}

/// Check if the image dimensions meet the resolution filter.
/// Must only save images with resolution greater than the threshold,
/// i.e., width > min_width OR height > min_height.
pub fn meets_resolution_limit(
    width: usize,
    height: usize,
    min_width: usize,
    min_height: usize,
) -> bool {
    width > min_width || height > min_height
}
