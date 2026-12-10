mod bktree;
mod grouping;
pub(crate) mod record;
pub mod walk;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AOrdering};

use anyhow::Result;
use rayon::prelude::*;

use crate::cache::CachedFile;
use crate::heic::{heic_header, jpeg_bytes, JpegSize};
use crate::types::{AnalyzeProgress, DuplicateGroup, FailedFile, FailedFileKind, ImageEntry, RetentionRule, ScanResult, SimilarityKind};

use self::bktree::BkTree;
use self::grouping::{mark_original, sort_by_date};
use self::record::{
    FileRecord, HeicExtra,
    build_cached_file, cache_key, make_record, parse_exif_date, phash_to_hex,
    resolve_phash_owned, restore_record,
};
use self::walk::is_heic;

pub use self::walk::collect_images;
pub use self::walk::collect_media;

fn visual_similarity(distance: u32) -> u8 {
    // Reserve 100% for BLAKE3 matches. Different images can share a gradient hash.
    let percent = (64 - distance) as f32 * 100.0 / 64.0;
    (percent.round() as u8).min(99)
}

pub fn find_duplicates<F1, F2>(
    directories: Vec<PathBuf>,
    prefetched_paths: Option<Vec<PathBuf>>,
    resource_dir: Option<PathBuf>,
    image_cache_dir: Option<PathBuf>,
    stop: Arc<AtomicBool>,
    phash_threshold: u32,
    cache: Option<std::sync::Arc<crate::cache::Cache>>,
    cross_date_phash: bool,
    fast_mode: bool,
    retention_rule: RetentionRule,
    scan_cb:    F1,
    analyze_cb: F2,
) -> Result<ScanResult>
where
    F1: Fn(usize, usize) + Send + Sync,
    F2: Fn(AnalyzeProgress) + Send + Sync,
{
    // Reuse the pre-enumerated list from directory_fingerprint if available,
    // otherwise enumerate again (avoids a second SMB traversal on NAS drives).
    let paths = prefetched_paths.unwrap_or_else(|| collect_images(&directories, Some(&stop)));
    let total = paths.len();
    if stop.load(AOrdering::Relaxed) { return Ok(ScanResult::interrupted(0, total)); }

    let mut ext_counts: HashMap<String, usize> = HashMap::new();
    for p in &paths {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("unknown").to_lowercase();
        *ext_counts.entry(ext).or_insert(0) += 1;
    }
    let mut ext_list: Vec<_> = ext_counts.into_iter().collect();
    ext_list.sort_by(|a, b| b.1.cmp(&a.1));
    tracing::debug!("{} images: {}", total,
        ext_list.iter().map(|(e, n)| format!("{}: {}", e, n)).collect::<Vec<_>>().join(", "));

    // ── Phase 1: incremental scan ────────────────────────────────────────────
    let _p1 = tracing::info_span!("phase1_hash", total).entered();
    let t1 = std::time::Instant::now();
    let path_strings: Vec<String> = paths.iter()
        .map(|p| cache_key(&p.to_string_lossy())).collect();
    let bulk_cache = cache.as_ref()
        .map(|c| c.get_bulk(&path_strings))
        .unwrap_or_default();

    // Validate all cached files before hashing any misses. Keep the original
    // path order for the later grouping phases regardless of which files hit.
    let mut results: Vec<Option<Result<FileRecord, FailedFileKind>>> = paths.par_iter()
        .zip(&path_strings)
        .map(|(path, key)| {
            if stop.load(AOrdering::Relaxed) { return None; }
            restore_record(path, bulk_cache.get(key)?, fast_mode).map(Ok)
        })
        .collect();
    let hits = results.iter().flatten().count();
    if stop.load(AOrdering::Relaxed) { return Ok(ScanResult::interrupted(hits, total)); }
    let counter = std::sync::atomic::AtomicUsize::new(hits);
    scan_cb(hits, total);
    tracing::debug!(cache.rows = cache.as_ref().map(|c| c.count()), cache.hits = hits,
        cache.misses = total - hits, "phase 1 cache stats");

    // Hash the remaining files one folder at a time and persist finished
    // batches even if the user stops in the middle of a folder.
    let mut start = 0;
    for folder in paths.chunk_by(|a, b| a.parent() == b.parent()) {
        if stop.load(AOrdering::Relaxed) { break; }

        let end = start + folder.len();
        let pending = std::sync::Mutex::new(Vec::with_capacity(5));
        results[start..end].par_iter_mut().enumerate().for_each(|(offset, slot)| {
            if slot.is_some() || stop.load(AOrdering::Relaxed) { return; }
            let idx = start + offset;
            let result = make_record(&paths[idx], fast_mode);
            if let (Ok(record), Some(c)) = (&result, &cache) {
                let key = &path_strings[idx];
                let other_hash = bulk_cache.get(key)
                    .filter(|old| old.data.blake3 == record.ex_hash)
                    .and_then(|old| old.data.phash_hex_for_mode(!fast_mode).map(str::to_owned));
                let (phash, fast_phash) = CachedFile::phash_pair_for_mode(
                    fast_mode, record.ph.as_ref().map(phash_to_hex), other_hash);
                let mut batch = pending.lock().unwrap();
                batch.push((key.clone(), record.mtime_key.clone(), build_cached_file(record, phash, fast_phash)));
                if batch.len() >= 5 {
                    let rows = std::mem::take(&mut *batch);
                    drop(batch);
                    let _ = c.put_batch(&rows);
                }
            }
            *slot = Some(result);
            scan_cb(counter.fetch_add(1, AOrdering::Relaxed) + 1, total);
        });
        if let Some(c) = &cache {
            let tail = pending.into_inner().unwrap();
            if !tail.is_empty() { let _ = c.put_batch(&tail); }
        }
        start = end;
    }

    // Collect failed files: paths where result is Err and scan was not stopped.
    let failed_files: Vec<FailedFile> = if stop.load(AOrdering::Relaxed) {
        vec![]
    } else {
        results.iter().zip(paths.iter())
            .filter_map(|(r, p)| match r {
                Some(Err(kind)) => Some(FailedFile {
                    path: p.to_string_lossy().to_string(),
                    kind: kind.clone(),
                }),
                _ => None,
            })
            .collect()
    };
    if !failed_files.is_empty() {
        tracing::debug!("phase 1: {} files failed to read", failed_files.len());
    }
    let records: Vec<FileRecord> = results.into_iter()
        .flatten()
        .filter_map(|r| r.ok())
        .collect();
    tracing::info!(
        records = records.len(),
        failed = failed_files.len(),
        elapsed_ms = t1.elapsed().as_millis(),
        "phase 1 done"
    );
    drop(_p1);

    if stop.load(AOrdering::Relaxed) {
        tracing::debug!("scan stopped by user — partial cache saved ({} records)", records.len());
        return Ok(ScanResult::interrupted(records.len(), total));
    }

    let mut grouped = vec![false; records.len()];
    let interrupted = || Ok(ScanResult::interrupted(records.len(), total));

    // Internal accumulator: stores record indices only during phases 2-5.
    // ImageEntry is cloned exactly once per group member in the final conversion
    // pass, after phase 5 has pruned any absorbed sameDate members — avoiding
    // allocations for entries that would otherwise be discarded.
    struct GroupBuild {
        kind:       SimilarityKind,
        indices:    Vec<usize>,    // indices into `records`, sorted by modified date
        similarity: Option<u8>,
    }
    let mut groups: Vec<GroupBuild> = Vec::new();

    // ── Phase 2: exact Blake3 hash ────────────────────────────────────────────
    let _p2 = tracing::info_span!("phase2_exact", records = records.len()).entered();
    analyze_cb(AnalyzeProgress { analyzed: 0, total: records.len(),
        phase: "Grouping exact duplicates…".into() });
    let mut exact_map: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, r) in records.iter().enumerate() {
        exact_map.entry(&r.ex_hash).or_default().push(i);
    }
    for (_, indices) in &exact_map {
        if indices.len() < 2 { continue; }
        indices.iter().for_each(|&i| grouped[i] = true);
        groups.push(GroupBuild { kind: SimilarityKind::Exact, indices: indices.to_vec(), similarity: Some(100) });
    }
    tracing::info!(exact_groups = groups.len(), "phase 2 done");
    drop(_p2);

    // ── Phase 3: perceptual hash (user threshold) ─────────────────────────────
    if stop.load(AOrdering::Relaxed) {
        tracing::debug!("scan stopped by user before phase 3");
        return interrupted();
    }
    let exact_only = phash_threshold == 0;
    let ungrouped_ph: Vec<usize> = if exact_only { Vec::new() } else {
        (0..records.len()).filter(|&i| !grouped[i]).collect()
    };
    let _p3 = tracing::info_span!("phase3_phash", candidates = ungrouped_ph.len()).entered();
    tracing::debug!("phase 3 (pHash): {} files to compare", ungrouped_ph.len());

    let t3 = std::time::Instant::now();

    let all_heic_indices: Vec<usize> = (0..records.len())
        .filter(|&i| is_heic(Path::new(&records[i].entry.path))).collect();
    let ungrouped_heic_indices: Vec<usize> = ungrouped_ph.iter().cloned()
        .filter(|&i| is_heic(Path::new(&records[i].entry.path))).collect();

    let heic_need_convert: Vec<usize> = ungrouped_heic_indices.iter().cloned()
        .filter(|&i| records[i].ph.is_none()).collect();
    // Exact duplicates only need a header lookup when dimensions are missing.
    let heic_need_dims_only: Vec<usize> = all_heic_indices.iter().cloned()
        .filter(|&i| grouped[i] && records[i].entry.width == 0).collect();
    let heic_count = heic_need_convert.len();
    let heic_total = ungrouped_heic_indices.len();
    let converted = heic_total - heic_count;

    tracing::debug!("phase 3: {} HEIC ({} need pHash, {} from cache, {} grouped need dims)",
        ungrouped_heic_indices.len(), heic_count,
        ungrouped_heic_indices.len() - heic_count,
        heic_need_dims_only.len());

    if heic_count > 0 {
        analyze_cb(AnalyzeProgress { analyzed: converted, total: heic_total,
            phase: "Converting images…".into() });
    }

    // ── Phase 3a+3b: load preview → hash → cache per file ────────────────────
    // Each file is written to cache immediately after hashing so that stopping
    // mid-scan doesn't require re-conversion on the next run.
    let phase3_counter = std::sync::atomic::AtomicUsize::new(converted);
    let mut heic_extra: HashMap<usize, HeicExtra> = heic_need_convert
        .par_iter()
        .filter_map(|&i| {
            if stop.load(AOrdering::Relaxed) { return None; }
            let path = PathBuf::from(&records[i].entry.path);
            let preview = jpeg_bytes(&path, resource_dir.as_deref(), image_cache_dir.as_deref(), JpegSize::Preview, Some(&stop)).ok()?;
            let entry = &records[i].entry;
            let (w, h, header_date) = if entry.width > 0 && entry.height > 0 { (entry.width, entry.height, None) }
                else { heic_header(&path, resource_dir.as_deref(), Some(&stop)) };
            let ph = crate::hasher::perceptual_hash_from_bytes(&preview, fast_mode).ok()?;
            let modified = parse_exif_date(&preview).or(header_date)
                .unwrap_or_else(|| records[i].entry.modified.clone());
            if let Some(ref c) = cache {
                let r = &records[i];
                let (phash, fast_phash) = CachedFile::phash_pair_for_mode(
                    fast_mode, Some(phash_to_hex(&ph)),
                    bulk_cache.get(&cache_key(&r.entry.path)).filter(|old| old.data.blake3 == r.ex_hash)
                        .and_then(|old| old.data.phash_hex_for_mode(!fast_mode).map(str::to_owned)));
                let _ = c.put_batch(&[(cache_key(&r.entry.path), r.mtime_key.clone(), CachedFile {
                    blake3:      r.ex_hash.clone(),
                    size_bytes:  r.entry.size_bytes,
                    phash,
                    fast_phash,
                    header_hash: r.header_hash.clone(),
                    width:       w,
                    height:      h,
                    modified:    modified.clone(),
                    blur_score:  None,
                })]);
            }
            let done = phase3_counter.fetch_add(1, AOrdering::Relaxed) + 1;
            analyze_cb(AnalyzeProgress { analyzed: done, total: heic_total,
                phase: "Converting images…".into() });
            Some((i, HeicExtra { ph, width: w, height: h, modified }))
        })
        .collect();

    for &i in &ungrouped_heic_indices {
        if stop.load(AOrdering::Relaxed) { return interrupted(); }
        if heic_extra.contains_key(&i) { continue; }
        if let Some(ph) = records[i].ph.clone() {
            heic_extra.insert(i, HeicExtra {
                ph,
                width:    records[i].entry.width,
                height:   records[i].entry.height,
                modified: records[i].entry.modified.clone(),
            });
        }
    }

    tracing::debug!("phase 3: {} HEIC converted+hashed in {:.1}s", heic_extra.len(), t3.elapsed().as_secs_f32());

    // Read original dimensions for exact duplicates without rendering pixels.
    // Cache dimensions immediately per file.
    let dims_only_map: HashMap<usize, (u32, u32)> = heic_need_dims_only
        .par_iter()
        .filter_map(|&i| {
            let path = PathBuf::from(&records[i].entry.path);
            if stop.load(AOrdering::Relaxed) { return None; }
            let (w, h, _) = heic_header(&path, resource_dir.as_deref(), Some(&stop));
            if w == 0 { return None; }
            if let Some(ref c) = cache {
                let r = &records[i];
                let key = cache_key(&r.entry.path);
                let existing = bulk_cache.get(&key);
                let _ = c.put_batch(&[(key, r.mtime_key.clone(), CachedFile {
                    blake3:      r.ex_hash.clone(),
                    size_bytes:  r.entry.size_bytes,
                    phash:       existing.and_then(|e| e.data.phash.clone()),
                    fast_phash:  existing.and_then(|e| e.data.fast_phash.clone()),
                    header_hash: r.header_hash.clone(),
                    width:       w,
                    height:      h,
                    modified:    r.entry.modified.clone(),
                    blur_score:  None,
                })]);
            }
            Some((i, (w, h)))
        })
        .collect();

    let grouped_heic_indices: Vec<usize> = all_heic_indices.iter().cloned()
        .filter(|&i| grouped[i]).collect();
    let grouped_heic_dims: HashMap<usize, (u32, u32)> = grouped_heic_indices
        .iter()
        .filter_map(|&i| {
            if let Some(&(w, h)) = dims_only_map.get(&i) { return Some((i, (w, h))); }
            if records[i].entry.width > 0 {
                return Some((i, (records[i].entry.width, records[i].entry.height)));
            }
            None
        })
        .collect();

    let entry_corrected = |i: usize| -> ImageEntry {
        let mut e = records[i].entry.clone();
        if let Some(extra) = heic_extra.get(&i) {
            if extra.width > 0  { e.width  = extra.width;  }
            if extra.height > 0 { e.height = extra.height; }
            e.modified = extra.modified.clone();
        } else if let Some(&(w, h)) = grouped_heic_dims.get(&i) {
            e.width  = w;
            e.height = h;
        }
        e
    };

    let finish_scan = |groups: Vec<GroupBuild>| {
        let mut final_groups: Vec<DuplicateGroup> = groups.into_iter().map(|gb| {
            let mut entries: Vec<ImageEntry> = gb.indices.into_iter().map(&entry_corrected).collect();
            mark_original(&mut entries, &retention_rule);
            sort_by_date(&mut entries);
            DuplicateGroup { kind: gb.kind, entries, similarity: gb.similarity }
        }).collect();
        final_groups.sort_by(|a, b| {
            a.entries.first().map(|e| e.modified.as_str())
                .cmp(&b.entries.first().map(|e| e.modified.as_str()))
        });
        tracing::info!(groups = final_groups.len(), failed_files = failed_files.len(), "scan complete");
        if stop.load(AOrdering::Relaxed) { return interrupted(); }
        Ok(ScanResult { groups: final_groups, failed_files, partial_progress: None })
    };

    if exact_only { return finish_scan(groups); }

    // 3c — pHash comparison with user threshold
    analyze_cb(AnalyzeProgress { analyzed: 0, total: ungrouped_ph.len(),
        phase: "Comparing similar images…".into() });

    let ph_pairs: Vec<(usize, &image_hasher::ImageHash)> = ungrouped_ph.iter()
        .filter_map(|&i| {
            let ph = records[i].ph.as_ref()
                .or_else(|| heic_extra.get(&i).map(|e| &e.ph))?;
            Some((i, ph))
        })
        .collect();

    tracing::debug!("phase 3c: comparing {} pHashes", ph_pairs.len());
    let t3c = std::time::Instant::now();
    let n = ph_pairs.len();
    let mut ph_grouped = vec![false; n];
    let mut last_ph_progress = std::time::Instant::now();

    // Fingerprint: blake3 over every (path, phash_bytes) in ph_pairs order.
    // A fingerprint match means the exact same ordered set of hashes will be
    // inserted into the tree, so the stored ph_idx values remain valid.
    let bktree_fingerprint = {
        let mut h = blake3::Hasher::new();
        for &(i, ph) in &ph_pairs {
            h.update(records[i].entry.path.as_bytes());
            h.update(ph.as_bytes());
        }
        h.finalize().to_hex().to_string()
    };

    // Try to load a previously serialised BK-tree for this exact hash set.
    // Fall back to building from scratch if absent or corrupt.
    let cached_blob = cache.as_ref()
        .and_then(|c| c.load_bktree_blob(&bktree_fingerprint, fast_mode));
    let tree_from_cache = cached_blob.is_some();

    // Build a BK-tree for O(n log n) candidate lookup instead of O(n²) scan.
    // For each ungrouped image A, the tree returns only the images within
    // `phash_threshold` Hamming distance — skipping the rest entirely.
    // Since A is always in its own cluster, complete-linkage requires every
    // member to be within threshold of A, so querying on A's hash yields the
    // complete candidate set without missing any valid member.
    let bk_tree = if let Some(tree) = cached_blob.as_deref()
        .and_then(|b| BkTree::deserialize(b))
        .filter(|t| t.nodes.len() == n)
    {
        tracing::debug!("phase 3c: BK-tree loaded from cache ({} nodes)", n);
        tree
    } else {
        let mut t = BkTree::new(n);
        for (i, (_, hash)) in ph_pairs.iter().enumerate() {
            if stop.load(AOrdering::Relaxed) { return interrupted(); }
            t.insert(i, (*hash).clone());
        }
        t
    };

    // Persist the tree if it was freshly built.
    if !tree_from_cache {
        if let Some(ref c) = cache {
            c.save_bktree_blob(&bktree_fingerprint, fast_mode, &bk_tree.serialize());
            tracing::debug!("phase 3c: BK-tree saved to cache ({} nodes)", n);
        }
    }

    // Complete-linkage greedy clustering (same semantics as before):
    // B is added to a cluster only if dist(B, X) ≤ threshold for EVERY existing
    // member X. This guarantees that the worst-case pairwise distance inside any
    // cluster never exceeds the threshold, so the displayed similarity is always
    // ≥ the value the user selected in the slider.
    // The BK-tree narrows the candidate set; the inner loop enforces the
    // complete-linkage constraint — results are identical to the O(n²) version.
    //
    // max_dist is tracked incrementally during formation — no post-loop needed.
    for a in 0..n {
        if stop.load(AOrdering::Relaxed) { return interrupted(); }
        if ph_grouped[a] { continue; }
        let mut cluster: Vec<usize> = vec![a];
        let mut max_dist = 0u32;

        // BK-tree returns only images within threshold of A — O(log n + k).
        // Sort to preserve ascending-index traversal order (determinism).
        let mut candidates = bk_tree.query(ph_pairs[a].1, phash_threshold);
        candidates.sort_unstable();

        'next_b: for b in candidates {
            if b <= a || ph_grouped[b] { continue; }
            for &x in &cluster {
                let d = ph_pairs[x].1.dist(ph_pairs[b].1);
                if d > phash_threshold {
                    continue 'next_b; // too far from some cluster member — skip
                }
                if d > max_dist { max_dist = d; }
            }
            cluster.push(b);
            ph_grouped[b] = true;
        }

        if cluster.len() < 2 { continue; }
        ph_grouped[a] = true;

        let g_indices: Vec<usize> = cluster.iter().map(|&pos| ph_pairs[pos].0).collect();
        for &pos in &cluster { grouped[ph_pairs[pos].0] = true; }
        groups.push(GroupBuild {
            kind: SimilarityKind::Similar,
            indices: g_indices,
            similarity: Some(visual_similarity(max_dist)),
        });

        let now = std::time::Instant::now();
        if now.duration_since(last_ph_progress).as_millis() >= 100 || a == n.saturating_sub(1) {
            last_ph_progress = now;
            analyze_cb(AnalyzeProgress { analyzed: a + 1, total: n,
                phase: "Comparing similar images…".into() });
        }
    }
    tracing::info!(similar_groups = groups.len(), elapsed_ms = t3c.elapsed().as_millis(), "phase 3 done");
    drop(_p3);

    // ── Phase 4: timestamp tag (fallback) ─────────────────────────────────────
    // Accumulates pHashes for sameDate members with NULL phash in older cache entries.
    let _p4 = tracing::info_span!("phase4_timestamp", records = records.len()).entered();
    let mut on_demand_phashes: HashMap<usize, image_hasher::ImageHash> = HashMap::new();

    analyze_cb(AnalyzeProgress { analyzed: 0, total: records.len(),
        phase: "Matching by filename timestamp…".into() });
    let mut ts_map: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, r) in records.iter().enumerate() {
        if grouped[i] { continue; }
        if let Some(tag) = &r.ts_tag { ts_map.entry(tag.as_str()).or_default().push(i); }
    }

    // `before` marks where sameDate groups start in `groups`; phase 5 reads
    // groups[before..].indices directly — no separate samedate_group_indices needed.
    let before = groups.len();
    for (_, indices) in &ts_map {
        if stop.load(AOrdering::Relaxed) { return interrupted(); }
        if indices.len() < 2 { continue; }

        // Compute intra-group similarity using minimum threshold (Hamming ≤ 16, ~75%)
        let min_hamming: u32 = 16;
        let member_phashes: Vec<Option<image_hasher::ImageHash>> = indices.iter()
            .map(|&i| resolve_phash_owned(i, &records, &heic_extra, &mut on_demand_phashes, fast_mode))
            .collect();

        let similarity = if member_phashes.iter().all(|ph| ph.is_some()) {
            let phashes: Vec<&image_hasher::ImageHash> = member_phashes.iter()
                .map(|ph| ph.as_ref().unwrap())
                .collect();
            let mut max_dist = 0u32;
            for x in 0..phashes.len() {
                for y in (x+1)..phashes.len() {
                    let d = phashes[x].dist(phashes[y]);
                    if d > max_dist { max_dist = d; }
                }
            }
            if max_dist <= min_hamming {
                Some(visual_similarity(max_dist))
            } else { None }
        } else { None };

        indices.iter().for_each(|&i| grouped[i] = true);
        groups.push(GroupBuild { kind: SimilarityKind::SameDate, indices: indices.to_vec(), similarity });
    }
    tracing::info!(samedate_groups = groups.len() - before, "phase 4 done");
    drop(_p4);

    // Persist on-demand pHashes to cache
    if let Some(ref c) = cache {
        let updates: Vec<(String, String, CachedFile)> = on_demand_phashes.iter()
            .map(|(&i, ph)| {
                let r = &records[i];
                (cache_key(&r.entry.path), r.mtime_key.clone(),
                    build_cached_file(r, Some(phash_to_hex(ph)), None))
            }).collect();
        if !updates.is_empty() {
            tracing::debug!("phase 4: writing {} on-demand pHashes to cache", updates.len());
            let _ = c.put_batch(&updates);
        }
    }

    // ── Phase 5: cross-group pHash between all sameDate members ───────────────
    // Compares all members across all sameDate groups using the minimum threshold
    // (Hamming ≤ 16, ~75%). Cross-group clusters are emitted as SameDate groups
    // with a similarity percentage. Members absorbed into a cross-group cluster
    // are removed from their original sameDate group; groups that become empty
    // or have only one member left are discarded.
    let num_samedate = groups.len() - before;
    if cross_date_phash && num_samedate >= 2 {
        let _p5 = tracing::info_span!("phase5_cross_group", samedate_groups = num_samedate).entered();
        tracing::debug!("phase 5: cross-group pHash across {} sameDate groups", num_samedate);

        let min_hamming: u32 = 16;

        // flat[i] = (record_idx, samedate_group_idx)
        // Built directly from groups[before..].indices — no separate Vec needed.
        let mut flat: Vec<(usize, usize)> = Vec::new();
        for (g, gb) in groups[before..].iter().enumerate() {
            for &r in &gb.indices {
                flat.push((r, g));
            }
        }

        let ph_flat: Vec<Option<image_hasher::ImageHash>> = flat.iter()
            .map(|&(ri, _)| resolve_phash_owned(ri, &records, &heic_extra, &mut on_demand_phashes, fast_mode))
            .collect();

        let m = flat.len();
        let mut sd_grouped = vec![false; m];

        // Build a BK-tree for O(n log n) cross-group candidate lookup,
        // mirroring phase 3. Avoids the O(n²) distance precomputation.
        let mut sd_tree = BkTree::new(m);
        for (i, ph) in ph_flat.iter().enumerate() {
            if let Some(hash) = ph { sd_tree.insert(i, hash.clone()); }
        }

        // For each sameDate group: set of absorbed record indices.
        // HashSet<usize> avoids the previous HashSet<String> (path clones).
        let mut absorbed_by_group: Vec<HashSet<usize>> = vec![HashSet::new(); num_samedate];

        let mut new_groups: Vec<GroupBuild> = Vec::new();

        for a in 0..m {
            if stop.load(AOrdering::Relaxed) { return interrupted(); }
            if sd_grouped[a] || ph_flat[a].is_none() { continue; }

            let mut cluster = vec![a];
            // Track seed-to-member max during formation; non-seed pairs are
            // augmented in the post-loop below.
            let mut max_dist = 0u32;

            // BK-tree returns only images within min_hamming of seed — O(log n + k).
            let mut candidates = sd_tree.query(ph_flat[a].as_ref().unwrap(), min_hamming);
            candidates.sort_unstable();

            for b in candidates {
                if b <= a || sd_grouped[b] { continue; }
                if flat[a].1 == flat[b].1 { continue; } // skip same-group pairs
                // ph_flat[b] is Some since it was inserted into the BK-tree.
                let d = ph_flat[a].as_ref().unwrap().dist(ph_flat[b].as_ref().unwrap());
                if d > max_dist { max_dist = d; }
                cluster.push(b);
                sd_grouped[b] = true;
            }

            if cluster.len() < 2 { continue; }
            // Because same-group pairs are skipped, any accepted b is from a
            // different sameDate group than a. cluster.len() >= 2 therefore
            // already guarantees the cluster spans >= 2 groups — no HashSet needed.

            sd_grouped[a] = true;

            // Augment max_dist with non-seed pairwise distances.
            for x in 1..cluster.len() {
                for y in (x + 1)..cluster.len() {
                    if let (Some(pa), Some(pb)) = (&ph_flat[cluster[x]], &ph_flat[cluster[y]]) {
                        let d = pa.dist(pb);
                        if d > max_dist { max_dist = d; }
                    }
                }
            }

            let similarity = Some(visual_similarity(max_dist));

            // Record absorbed record indices per source group for later pruning.
            for &idx in &cluster {
                absorbed_by_group[flat[idx].1].insert(flat[idx].0);
            }

            // Store record indices only — ImageEntry cloned in the final pass.
            let g_indices: Vec<usize> = cluster.iter().map(|&idx| flat[idx].0).collect();

            // Cross-group clusters are labelled SameDate with a similarity score
            // so the user can see they were linked by date AND visual similarity.
            new_groups.push(GroupBuild { kind: SimilarityKind::SameDate, indices: g_indices, similarity });
        }

        if !new_groups.is_empty() {
            // Rebuild sameDate groups: remove absorbed members, drop groups with < 2 left.
            // groups[before + g] corresponds to the g-th sameDate group.
            let samedate_start = before;

            // Vec<bool> instead of HashSet<usize> — group positions are contiguous
            // indices bounded by groups.len(), so a flag array gives O(1) lookup
            // with better cache behaviour.
            let mut remove_flags = vec![false; groups.len()];
            for g in 0..num_samedate {
                if absorbed_by_group[g].is_empty() { continue; }
                let group_pos = samedate_start + g;
                if group_pos >= groups.len() { continue; }
                // Remove absorbed record indices — O(1) per member, no string comparison.
                groups[group_pos].indices.retain(|i| !absorbed_by_group[g].contains(i));
                // If fewer than 2 members remain, mark for removal.
                if groups[group_pos].indices.len() < 2 {
                    remove_flags[group_pos] = true;
                }
                // mark_original is deferred to the final conversion pass.
            }

            let fully_absorbed = remove_flags.iter().filter(|&&f| f).count();
            if fully_absorbed > 0 {
                let mut i = 0usize;
                groups.retain(|_| { let keep = !remove_flags[i]; i += 1; keep });
            }

            tracing::debug!("phase 5: {} cross-group clusters, {} sameDate groups removed, {} partially pruned",
                new_groups.len(),
                fully_absorbed,
                absorbed_by_group.iter().filter(|s| !s.is_empty()).count().saturating_sub(fully_absorbed));

            groups.extend(new_groups);
        } else {
            tracing::debug!("phase 5: no cross-group clusters found");
        }
    }

    finish_scan(groups)
}

/// Re-apply a retention rule to an already-scanned set of groups without a full rescan.
///
/// For each group: clears `is_original` on all entries, then re-marks the one
/// entry that best satisfies `rule`. Called from the `apply_retention_rule` Tauri command.
pub fn apply_retention_rule(mut groups: Vec<DuplicateGroup>, rule: &RetentionRule) -> Vec<DuplicateGroup> {
    for g in &mut groups {
        mark_original(&mut g.entries, rule);
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayImage, Luma};

    #[test]
    fn only_identical_files_are_exact() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("20260403_134337_a.png");
        let next = dir.path().join("20260403_134337_b.png");
        let original = dir.path().join("original.png");
        let copy = dir.path().join("copy.png");
        // Different solid colors have the same gradient hash. The shared timestamp
        // also exercises the filename fallback when the slider is at 100%.
        for (path, shade) in [(&photo, 40), (&next, 80), (&original, 120)] {
            GrayImage::from_pixel(32, 32, Luma([shade])).save(path).unwrap();
        }
        std::fs::copy(&original, &copy).unwrap();

        let cache_dir = tempfile::tempdir().unwrap();
        let cache = Arc::new(crate::cache::Cache::open(cache_dir.path()).unwrap());
        for (threshold, fast_mode) in [(6, false), (6, true), (0, true)] {
            let result = find_duplicates(
                vec![dir.path().to_owned()], None, None, None,
                Arc::new(AtomicBool::new(false)), threshold, Some(cache.clone()), true, fast_mode,
                RetentionRule::HighestResolution, |_, _| {}, |_| {},
            ).unwrap();
            assert!(result.failed_files.is_empty());
            let check_group = |kind, expected_paths: [&Path; 2], score| {
                let group = result.groups.iter().find(|g| g.kind == kind).unwrap();
                let mut paths: Vec<_> = group.entries.iter().map(|e| Path::new(&e.path)).collect();
                paths.sort();
                assert_eq!(paths, expected_paths);
                assert_eq!(group.similarity, Some(score));
            };
            check_group(SimilarityKind::Exact, [&copy, &original], 100);
            if threshold == 0 {
                assert_eq!(result.groups.len(), 1);
            } else {
                assert_eq!(result.groups.len(), 2);
                check_group(SimilarityKind::Similar, [&photo, &next], 99);
            }
        }
    }
}
