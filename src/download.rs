use anyhow::{anyhow, Context, Result};
use futures::StreamExt;
use reqwest::Client;
use std::path::Path;
use tokio::fs::File as TokioFile;
use tokio::io::AsyncWriteExt;

#[derive(Debug)]
pub enum DownloadResult {
    Success { width: usize, height: usize },
    ResolutionMismatch { width: usize, height: usize },
}

/// Download image checking dimensions with Range request (0-65535 bytes) first.
/// If server doesn't support range requests (returns 200), stream & check first 64KB on the fly.
pub async fn download_image(
    client: &Client,
    url: &str,
    target_path: &Path,
    min_width: usize,
    min_height: usize,
    pb: Option<&indicatif::ProgressBar>,
) -> Result<DownloadResult> {
    // Attempt range request for headers (first 64KB)
    let response = client
        .get(url)
        .header(reqwest::header::RANGE, "bytes=0-65535")
        .send()
        .await?;

    let status = response.status();
    if status == reqwest::StatusCode::PARTIAL_CONTENT {
        // Server honors range requests (206 Partial Content)
        let bytes = response.bytes().await?;
        match imagesize::blob_size(&bytes) {
            Ok(dim) => {
                if crate::filter::meets_resolution_limit(dim.width, dim.height, min_width, min_height) {
                    // Resolution limit satisfied. Start full download to save file.
                    download_full(client, url, target_path, pb).await
                } else {
                    Ok(DownloadResult::ResolutionMismatch {
                        width: dim.width,
                        height: dim.height,
                    })
                }
            }
            Err(_) => {
                // If 64KB was not enough to determine dimensions, fall back to full download then check
                download_full_and_check(client, url, target_path, min_width, min_height, pb).await
            }
        }
    } else if status == reqwest::StatusCode::OK {
        // Server does not support range requests (200 OK), sent full file.
        // Stream and check the first 64KB on the fly, saving to disk.
        download_stream_and_check(response, target_path, min_width, min_height, pb).await
    } else {
        let error_status = response.error_for_status();
        match error_status {
            Ok(_) => Err(anyhow!("Unexpected response status: {}", status)),
            Err(e) => Err(anyhow::Error::from(e)),
        }
    }
}

/// Helper to download the full image and perform cleanup on failure.
async fn download_full(
    client: &Client,
    url: &str,
    target_path: &Path,
    pb: Option<&indicatif::ProgressBar>,
) -> Result<DownloadResult> {
    let res = download_full_inner(client, url, target_path, pb).await;
    if res.is_err() {
        let _ = tokio::fs::remove_file(target_path).await;
    }
    res
}

async fn download_full_inner(
    client: &Client,
    url: &str,
    target_path: &Path,
    pb: Option<&indicatif::ProgressBar>,
) -> Result<DownloadResult> {
    let response = client.get(url).send().await?.error_for_status()?;

    let content_length = response
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|val| val.to_str().ok())
        .and_then(|val| val.parse::<u64>().ok());

    if let Some(p) = pb {
        if let Some(len) = content_length {
            p.set_length(len);
        }
    }

    let mut file = TokioFile::create(target_path).await?;
    let mut stream = response.bytes_stream();
    while let Some(chunk_result) = stream.next().await {
        let chunk = chunk_result.context("Error reading full download stream chunk")?;
        file.write_all(&chunk)
            .await
            .context("Error writing full download stream chunk to file")?;
        if let Some(p) = pb {
            p.inc(chunk.len() as u64);
        }
    }
    file.flush().await?;
    drop(file);

    // Read dimensions from the downloaded file
    let size = match imagesize::size(target_path) {
        Ok(dim) => dim,
        Err(_) => imagesize::ImageSize { width: 0, height: 0 },
    };

    Ok(DownloadResult::Success {
        width: size.width,
        height: size.height,
    })
}

/// Download full file and check resolution at the end (or from the downloaded file).
async fn download_full_and_check(
    client: &Client,
    url: &str,
    target_path: &Path,
    min_width: usize,
    min_height: usize,
    pb: Option<&indicatif::ProgressBar>,
) -> Result<DownloadResult> {
    let res = download_full(client, url, target_path, pb).await?;
    if let DownloadResult::Success { width, height } = res {
        if crate::filter::meets_resolution_limit(width, height, min_width, min_height) {
            Ok(DownloadResult::Success { width, height })
        } else {
            let _ = tokio::fs::remove_file(target_path).await;
            Ok(DownloadResult::ResolutionMismatch { width, height })
        }
    } else {
        Ok(res)
    }
}

/// Stream the response body, buffering the first 64KB to check size.
/// If resolution filter fails, abort download, close file and delete it.
async fn download_stream_and_check(
    response: reqwest::Response,
    target_path: &Path,
    min_width: usize,
    min_height: usize,
    pb: Option<&indicatif::ProgressBar>,
) -> Result<DownloadResult> {
    let res = download_stream_and_check_inner(response, target_path, min_width, min_height, pb).await;
    if res.is_err() {
        let _ = tokio::fs::remove_file(target_path).await;
    }
    res
}

async fn download_stream_and_check_inner(
    response: reqwest::Response,
    target_path: &Path,
    min_width: usize,
    min_height: usize,
    pb: Option<&indicatif::ProgressBar>,
) -> Result<DownloadResult> {
    let content_length = response
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|val| val.to_str().ok())
        .and_then(|val| val.parse::<u64>().ok());

    if let Some(p) = pb {
        if let Some(len) = content_length {
            p.set_length(len);
        }
    }

    let mut file = TokioFile::create(target_path)
        .await
        .context("Failed to create target file")?;

    let mut stream = response.bytes_stream();
    let mut buffer = Vec::new();
    let mut checked = false;
    let mut resolution_ok = false;
    let mut width = 0;
    let mut height = 0;

    while let Some(chunk_result) = stream.next().await {
        let chunk = chunk_result.context("Error reading response stream chunk")?;

        file.write_all(&chunk)
            .await
            .context("Failed to write stream chunk to file")?;

        if let Some(p) = pb {
            p.inc(chunk.len() as u64);
        }

        if !checked {
            buffer.extend_from_slice(&chunk);
            // Try to parse from the buffered data
            match imagesize::blob_size(&buffer) {
                Ok(dim) => {
                    checked = true;
                    width = dim.width;
                    height = dim.height;
                    if crate::filter::meets_resolution_limit(dim.width, dim.height, min_width, min_height) {
                        resolution_ok = true;
                    } else {
                        resolution_ok = false;
                        break; // Stop streaming immediately
                    }
                }
                Err(_) => {
                    // Continue buffering. If we have buffered more than 256KB and still cannot parse,
                    // we'll stop trying on the fly and check at the end.
                    if buffer.len() > 262_144 {
                        checked = true;
                        resolution_ok = true; // continue downloading and check at the end
                    }
                }
            }
        }
    }

    file.flush().await?;
    drop(file);

    // If stream finished but we did not parse the dimensions yet, try one last check on the full buffer
    if !checked {
        match imagesize::blob_size(&buffer) {
            Ok(dim) => {
                width = dim.width;
                height = dim.height;
                resolution_ok = crate::filter::meets_resolution_limit(dim.width, dim.height, min_width, min_height);
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(target_path).await;
                return Err(anyhow!("Could not parse image dimensions: {}", e));
            }
        }
    }

    if resolution_ok {
        Ok(DownloadResult::Success { width, height })
    } else {
        let _ = tokio::fs::remove_file(target_path).await;
        Ok(DownloadResult::ResolutionMismatch { width, height })
    }
}
