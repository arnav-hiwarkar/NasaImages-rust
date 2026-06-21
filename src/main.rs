mod api;
mod download;
mod filter;
mod util;

use anyhow::{Context, Result};
use clap::Parser;
use futures::StreamExt;
use reqwest::Client;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Semaphore;

#[derive(Parser, Debug, Clone)]
#[command(
    name = "nasa-wallpapers",
    about = "NASA Image Downloader with resolution filter"
)]
struct Args {
    /// Search query
    #[arg(long, short = 'q')]
    query: String,

    /// Maximum number of images to download
    #[arg(long, short = 'm', default_value_t = 50)]
    max_images: usize,

    /// Minimum width of the image to keep
    #[arg(long, default_value_t = 1920)]
    min_width: usize,

    /// Minimum height of the image to keep
    #[arg(long, default_value_t = 1080)]
    min_height: usize,

    /// Output directory for downloaded images
    #[arg(long, short = 'o', default_value = "./nasa_wallpapers")]
    output_dir: PathBuf,

    /// Maximum concurrent downloads
    #[arg(long, short = 'c', default_value_t = 50)]
    concurrency: usize,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    // Ensure output directory exists
    tokio::fs::create_dir_all(&args.output_dir)
        .await
        .context("Failed to create output directory")?;

    let client = Client::new();
    let downloaded_count = Arc::new(AtomicUsize::new(0));
    let semaphore = Arc::new(Semaphore::new(args.concurrency));
    let mp = Arc::new(indicatif::MultiProgress::new());
    let args_arc = Arc::new(args);

    let mut page = 1;

    println!(
        "Starting download for query '{}' (max images: {}, resolution: > {}x{} or > {}x{}, output: {:?})",
        args_arc.query,
        args_arc.max_images,
        args_arc.min_width,
        args_arc.min_height,
        args_arc.min_width,
        args_arc.min_height,
        args_arc.output_dir
    );

    while downloaded_count.load(Ordering::Relaxed) < args_arc.max_images {
        let items = match api::search_nasa(&client, &args_arc.query, page).await {
            Ok(items) => items,
            Err(e) => {
                eprintln!("Error searching NASA API on page {}: {:?}", page, e);
                break;
            }
        };

        if items.is_empty() {
            println!("No more images found from NASA Images API.");
            break;
        }

        println!(
            "Page {}: found {} search items. Processing concurrently...",
            page,
            items.len()
        );

        let client_clone = client.clone();
        let args_clone = args_arc.clone();
        let downloaded_count_clone = downloaded_count.clone();
        let sem_clone = semaphore.clone();
        let mp_clone = mp.clone();

        let stream = futures::stream::iter(items).map(|item| {
            let client = client_clone.clone();
            let args = args_clone.clone();
            let downloaded_count = downloaded_count_clone.clone();
            let sem = sem_clone.clone();
            let mp = mp_clone.clone();
            async move {
                if downloaded_count.load(Ordering::Relaxed) >= args.max_images {
                    return Ok(());
                }

                // Acquire semaphore permit to limit concurrency
                let _permit = sem.acquire_owned().await.unwrap();

                process_item(&client, &item, &args, &downloaded_count, Some(&mp)).await
            }
        });

        let mut results = stream.buffer_unordered(args_arc.concurrency);
        while let Some(res) = results.next().await {
            if let Err(e) = res {
                eprintln!("Error processing item: {:?}", e);
            }
            if downloaded_count.load(Ordering::Relaxed) >= args_arc.max_images {
                break;
            }
        }

        page += 1;
    }

    println!(
        "\nFinished. Successfully downloaded {} high-resolution images to {:?}.",
        downloaded_count.load(Ordering::Relaxed),
        args_arc.output_dir
    );

    Ok(())
}

async fn process_item(
    client: &Client,
    item: &api::NasaImageMetadata,
    args: &Args,
    downloaded_count: &AtomicUsize,
    mp: Option<&indicatif::MultiProgress>,
) -> Result<()> {
    // Fetch assets for NASA ID
    let asset_urls = match api::fetch_assets(client, &item.nasa_id).await {
        Ok(urls) => urls,
        Err(e) => {
            eprintln!("Failed to fetch assets for {}: {:?}", item.nasa_id, e);
            return Ok(()); // skip to preserve other downloads
        }
    };

    // Pre-filter and rank candidates (orig, large, medium)
    let candidates = filter::get_ranked_candidates(&asset_urls);
    if candidates.is_empty() {
        return Ok(());
    }

    let sanitized_title = util::sanitize_filename(&item.title);

    for candidate_url in candidates {
        if downloaded_count.load(Ordering::Relaxed) >= args.max_images {
            break;
        }

        let ext = util::get_extension_from_url(&candidate_url);
        let target_path = util::get_unique_filepath(&args.output_dir, &sanitized_title, &ext);

        let pb = indicatif::ProgressBar::new_spinner();
        let pb = if let Some(m) = mp {
            m.add(pb)
        } else {
            pb
        };

        pb.set_style(
            indicatif::ProgressStyle::default_spinner()
                .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {bytes}/{total_bytes} ({eta}) {msg}")
                .unwrap()
                .progress_chars("#>-")
        );
        pb.set_message(format!("Downloading {}...", sanitized_title));

        match download::download_image(
            client,
            &candidate_url,
            &target_path,
            args.min_width,
            args.min_height,
            Some(&pb),
        )
        .await
        {
            Ok(download::DownloadResult::Success { width, height }) => {
                pb.finish_with_message(format!(
                    "✓ Saved {} ({}x{})",
                    sanitized_title, width, height
                ));
                downloaded_count.fetch_add(1, Ordering::Relaxed);
                break; // Downloaded successfully. Discard lower resolution candidates.
            }
            Ok(download::DownloadResult::ResolutionMismatch { width, height }) => {
                pb.abandon_with_message(format!(
                    "✗ Skipped {} ({}x{} < {}x{} threshold)",
                    sanitized_title, width, height, args.min_width, args.min_height
                ));
                // Try next-best candidate
            }
            Err(e) => {
                pb.abandon_with_message(format!(
                    "⚠ Error downloading candidate for {}: {}",
                    sanitized_title, e
                ));
                // Try next-best candidate
            }
        }
    }

    Ok(())
}
