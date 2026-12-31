// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Collision-free, bounded LRU Kitty image ID and active virtual placement registry.

use crate::tty::Proto;
use crate::tty::kitty::{encode_image_upload, encode_virtual_delete, encode_virtual_placement};
use std::collections::{HashMap, HashSet};

pub const MAX_UPLOADED_IMAGES: usize = 256;
pub const MAX_UPLOADED_BYTES: usize = 64 * 1024 * 1024;
const MAX_ID_24BIT: u32 = 0x00FF_FFFF;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetKind {
    Diagram,
    MathDisplay,
    MathInline,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageAssetKey {
    pub kind: AssetKind,
    pub content: String,
    pub target_px_w: u32,
    pub target_px_h: u32,
    pub logical_width_key: u32,
    pub palette_fingerprint: u64,
}

impl ImageAssetKey {
    pub fn new(
        kind: AssetKind,
        content: impl Into<String>,
        target_px_w: u32,
        target_px_h: u32,
        logical_width_key: u32,
        palette_fingerprint: u64,
    ) -> Self {
        Self {
            kind,
            content: content.into(),
            target_px_w,
            target_px_h,
            logical_width_key,
            palette_fingerprint,
        }
    }
}

pub struct FrameImageRef<'a> {
    pub image_id: u32,
    pub placement_id: u32,
    pub cols: u16,
    pub rows: u16,
    pub png: &'a [u8],
}

#[derive(Clone, Copy, Debug)]
struct UploadedEntry {
    bytes: usize,
    last_used: u64,
}

#[derive(Clone, Debug)]
pub struct ImageRegistry {
    key_to_id: HashMap<ImageAssetKey, u32>,
    id_to_key: HashMap<u32, ImageAssetKey>,
    uploaded: HashMap<u32, UploadedEntry>,
    active_placements: HashMap<(u32, u32), (u16, u16)>,
    pending_deletes: Vec<u32>,
    next_id: u32,
    tick: u64,
    total_uploaded_bytes: usize,
    max_images: usize,
    max_bytes: usize,
}

impl Default for ImageRegistry {
    fn default() -> Self {
        Self::new(MAX_UPLOADED_IMAGES, MAX_UPLOADED_BYTES)
    }
}

impl ImageRegistry {
    pub fn new(max_images: usize, max_bytes: usize) -> Self {
        Self {
            key_to_id: HashMap::new(),
            id_to_key: HashMap::new(),
            uploaded: HashMap::new(),
            active_placements: HashMap::new(),
            pending_deletes: Vec::new(),
            next_id: 1,
            tick: 0,
            total_uploaded_bytes: 0,
            max_images: max_images.max(1),
            max_bytes: max_bytes.max(1),
        }
    }

    /// Assigns a unique 24-bit `image_id` by exact key equality (zero truncated hash collision).
    pub fn id_for(&mut self, key: ImageAssetKey) -> u32 {
        if let Some(&id) = self.key_to_id.get(&key) {
            return id;
        }
        // Keep un-uploaded lookup entries bounded across long editing sessions.
        if self.key_to_id.len() >= self.max_images.saturating_mul(8) {
            self.prune_unuploaded_keys();
        }
        let id = self.allocate_id();
        self.key_to_id.insert(key.clone(), id);
        self.id_to_key.insert(id, key);
        id
    }

    pub fn uploaded_count(&self) -> usize {
        self.uploaded.len()
    }

    pub fn uploaded_bytes(&self) -> usize {
        self.total_uploaded_bytes
    }

    pub fn all_uploaded_ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.uploaded.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// Returns and clears all queued delete IDs plus uploaded IDs without re-queuing them.
    pub fn drain_all_for_teardown(&mut self) -> Vec<u32> {
        let mut ids: std::collections::BTreeSet<u32> = self.uploaded.keys().copied().collect();
        ids.extend(self.pending_deletes.drain(..));
        self.uploaded.clear();
        self.active_placements.clear();
        self.key_to_id.clear();
        self.id_to_key.clear();
        self.total_uploaded_bytes = 0;
        ids.into_iter().collect()
    }

    /// Marks all currently uploaded terminal images for deletion at the start of the next frame.
    pub fn queue_clear_all(&mut self) {
        let ids = self.all_uploaded_ids();
        self.pending_deletes.extend(ids);
        self.uploaded.clear();
        self.active_placements.clear();
        self.key_to_id.clear();
        self.id_to_key.clear();
        self.total_uploaded_bytes = 0;
    }

    /// Encodes queued deletes, LRU evictions, new `a=t` uploads, and `a=p,U=1` placements into `out`
    /// so every placeholder cell flushed afterward references an already-uploaded image.
    pub fn sync_frame_resources(
        &mut self,
        items: &[FrameImageRef<'_>],
        proto: Proto,
        out: &mut Vec<u8>,
    ) {
        let protected: HashSet<u32> = if proto == Proto::Kitty {
            items.iter().map(|i| i.image_id).collect()
        } else {
            HashSet::new()
        };
        let items_by_id: HashMap<u32, &FrameImageRef<'_>> = if proto == Proto::Kitty {
            items.iter().map(|i| (i.image_id, i)).collect()
        } else {
            HashMap::new()
        };
        let mut retained_transient: HashSet<u32> = HashSet::new();
        let mut next_pending_deletes = Vec::new();
        if !self.pending_deletes.is_empty() {
            let deletes = std::mem::take(&mut self.pending_deletes);
            for id in deletes {
                if proto == Proto::Kitty
                    && !self.uploaded.contains_key(&id)
                    && let Some(item) = items_by_id.get(&id)
                {
                    let png_len = item.png.len();
                    self.evict_for(png_len, &protected, out);
                    let fits_limits = self.uploaded.len() < self.max_images
                        && self.total_uploaded_bytes.saturating_add(png_len) <= self.max_bytes;
                    if fits_limits {
                        let tick = self.next_tick();
                        self.uploaded.insert(
                            id,
                            UploadedEntry {
                                bytes: png_len,
                                last_used: tick,
                            },
                        );
                        self.total_uploaded_bytes =
                            self.total_uploaded_bytes.saturating_add(png_len);
                    } else {
                        retained_transient.insert(id);
                        next_pending_deletes.push(id);
                    }
                    continue;
                }
                self.active_placements.retain(|(aid, _), _| *aid != id);
                if !self.uploaded.contains_key(&id)
                    && let Some(key) = self.id_to_key.remove(&id)
                {
                    self.key_to_id.remove(&key);
                }
                out.extend_from_slice(encode_virtual_delete(id).as_bytes());
            }
        }
        if proto != Proto::Kitty {
            self.active_placements.clear();
            return;
        }

        let active_pairs: HashSet<(u32, u32)> =
            items.iter().map(|i| (i.image_id, i.placement_id)).collect();
        self.active_placements
            .retain(|pair, _| active_pairs.contains(pair));

        for item in items {
            let needs_upload = !self.uploaded.contains_key(&item.image_id)
                && !retained_transient.contains(&item.image_id);
            if needs_upload {
                let png_len = item.png.len();
                self.evict_for(png_len, &protected, out);
                out.extend_from_slice(encode_image_upload(item.image_id, item.png).as_bytes());
                let tick = self.next_tick();
                let fits_limits = self.uploaded.len() < self.max_images
                    && self.total_uploaded_bytes.saturating_add(png_len) <= self.max_bytes;
                if fits_limits {
                    self.uploaded.insert(
                        item.image_id,
                        UploadedEntry {
                            bytes: png_len,
                            last_used: tick,
                        },
                    );
                    self.total_uploaded_bytes = self.total_uploaded_bytes.saturating_add(png_len);
                } else {
                    next_pending_deletes.push(item.image_id);
                }
            } else if let Some(entry) = self.uploaded.get_mut(&item.image_id) {
                self.tick = self.tick.wrapping_add(1);
                entry.last_used = self.tick;
            }

            let pair = (item.image_id, item.placement_id);
            let dims = (item.cols, item.rows);
            if self.active_placements.get(&pair).copied() != Some(dims) {
                out.extend_from_slice(
                    encode_virtual_placement(
                        item.image_id,
                        item.placement_id,
                        item.cols,
                        item.rows,
                    )
                    .as_bytes(),
                );
                self.active_placements.insert(pair, dims);
            }
        }
        // Oversized single frames are scheduled for reclamation (or promotion) on the next commit.
        self.pending_deletes = next_pending_deletes;
    }

    fn evict_for(&mut self, incoming_bytes: usize, protected: &HashSet<u32>, out: &mut Vec<u8>) {
        while self.uploaded.len() >= self.max_images
            || self.total_uploaded_bytes.saturating_add(incoming_bytes) > self.max_bytes
        {
            let Some(victim) = self
                .uploaded
                .iter()
                .filter(|(id, _)| !protected.contains(id))
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(id, _)| *id)
            else {
                break;
            };
            if let Some(removed) = self.uploaded.remove(&victim) {
                self.total_uploaded_bytes = self.total_uploaded_bytes.saturating_sub(removed.bytes);
            }
            self.active_placements.retain(|(id, _), _| *id != victim);
            if let Some(key) = self.id_to_key.remove(&victim) {
                self.key_to_id.remove(&key);
            }
            out.extend_from_slice(encode_virtual_delete(victim).as_bytes());
        }
    }

    fn prune_unuploaded_keys(&mut self) {
        let uploaded = &self.uploaded;
        let id_to_key = &mut self.id_to_key;
        self.key_to_id.retain(|_, id| {
            let keep = uploaded.contains_key(id);
            if !keep {
                id_to_key.remove(id);
            }
            keep
        });
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    fn allocate_id(&mut self) -> u32 {
        let mut candidate = self.next_id;
        for _ in 0..MAX_ID_24BIT {
            if candidate == 0 || candidate > MAX_ID_24BIT {
                candidate = 1;
            }
            if !self.id_to_key.contains_key(&candidate) && !self.uploaded.contains_key(&candidate) {
                self.next_id = if candidate >= MAX_ID_24BIT {
                    1
                } else {
                    candidate + 1
                };
                return candidate;
            }
            candidate = candidate.wrapping_add(1);
        }
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assigns_distinct_ids_for_previously_colliding_formulas_and_resends_placements() {
        let mut reg = ImageRegistry::new(4, 1024);
        let id_a = reg.id_for(ImageAssetKey::new(
            AssetKind::MathInline,
            "10150",
            64,
            32,
            0,
            7,
        ));
        let id_b = reg.id_for(ImageAssetKey::new(
            AssetKind::MathInline,
            "9215",
            64,
            32,
            0,
            7,
        ));
        assert_ne!(id_a, id_b);
        assert_eq!(
            reg.id_for(ImageAssetKey::new(
                AssetKind::MathInline,
                "10150",
                64,
                32,
                0,
                7
            )),
            id_a
        );

        let png = b"PNG";
        let mut out = Vec::new();
        reg.sync_frame_resources(
            &[FrameImageRef {
                image_id: id_a,
                placement_id: 1,
                cols: 10,
                rows: 5,
                png,
            }],
            Proto::Kitty,
            &mut out,
        );
        let s1 = String::from_utf8(out).unwrap();
        assert!(s1.contains(&format!("a=t,f=100,i={id_a}")));
        assert!(s1.contains(&format!("a=p,U=1,i={id_a},p=1,c=10,r=5")));

        // Same placement and dimensions emit zero bytes.
        let mut out2 = Vec::new();
        reg.sync_frame_resources(
            &[FrameImageRef {
                image_id: id_a,
                placement_id: 1,
                cols: 10,
                rows: 5,
                png,
            }],
            Proto::Kitty,
            &mut out2,
        );
        assert!(out2.is_empty());

        // A -> B -> A resends `a=p,U=1` for A without re-uploading `a=t`.
        let mut out_b = Vec::new();
        reg.sync_frame_resources(
            &[FrameImageRef {
                image_id: id_b,
                placement_id: 1,
                cols: 8,
                rows: 4,
                png,
            }],
            Proto::Kitty,
            &mut out_b,
        );
        let mut out_a_again = Vec::new();
        reg.sync_frame_resources(
            &[FrameImageRef {
                image_id: id_a,
                placement_id: 1,
                cols: 10,
                rows: 5,
                png,
            }],
            Proto::Kitty,
            &mut out_a_again,
        );
        let s3 = String::from_utf8(out_a_again).unwrap();
        assert!(!s3.contains("a=t,"), "cached image should not re-upload");
        assert!(s3.contains(&format!("a=p,U=1,i={id_a},p=1,c=10,r=5")));

        // LRU eviction deletes oldest image when capacity is exceeded.
        let mut out_evict = Vec::new();
        let mut ids = Vec::new();
        for i in 0..5 {
            let id = reg.id_for(ImageAssetKey::new(
                AssetKind::Diagram,
                format!("d{i}"),
                32,
                32,
                560,
                1,
            ));
            ids.push(id);
            reg.sync_frame_resources(
                &[FrameImageRef {
                    image_id: id,
                    placement_id: 1,
                    cols: 2,
                    rows: 1,
                    png: &[0u8; 64],
                }],
                Proto::Kitty,
                &mut out_evict,
            );
        }
        assert!(reg.uploaded_count() <= 4);
        assert!(
            String::from_utf8(out_evict)
                .unwrap()
                .contains(&format!("a=d,d=I,i={id_b}"))
        );
    }

    #[test]
    fn promotes_continuously_visible_oversized_image_without_delete_reupload_churn() {
        let mut reg = ImageRegistry::new(1, 1024);
        let id_a = reg.id_for(ImageAssetKey::new(AssetKind::Diagram, "A", 16, 16, 0, 1));
        let id_b = reg.id_for(ImageAssetKey::new(AssetKind::Diagram, "B", 16, 16, 0, 1));
        let a = FrameImageRef {
            image_id: id_a,
            placement_id: 1,
            cols: 2,
            rows: 1,
            png: b"AAA",
        };
        let b = FrameImageRef {
            image_id: id_b,
            placement_id: 1,
            cols: 2,
            rows: 1,
            png: b"BBB",
        };

        let mut out1 = Vec::new();
        reg.sync_frame_resources(&[a, b], Proto::Kitty, &mut out1);

        let mut out2 = Vec::new();
        reg.sync_frame_resources(
            &[FrameImageRef {
                image_id: id_b,
                placement_id: 1,
                cols: 2,
                rows: 1,
                png: b"BBB",
            }],
            Proto::Kitty,
            &mut out2,
        );
        let s2 = String::from_utf8(out2).unwrap();
        assert!(s2.contains(&format!("a=d,d=I,i={id_a}")), "{s2}");
        assert!(!s2.contains(&format!("a=d,d=I,i={id_b}")), "{s2}");
        assert!(!s2.contains(&format!("a=t,f=100,i={id_b}")), "{s2}");

        let mut out3 = Vec::new();
        reg.sync_frame_resources(
            &[FrameImageRef {
                image_id: id_b,
                placement_id: 1,
                cols: 2,
                rows: 1,
                png: b"BBB",
            }],
            Proto::Kitty,
            &mut out3,
        );
        assert!(out3.is_empty(), "frame 3 should be zero bytes");
        assert_eq!(
            reg.id_for(ImageAssetKey::new(AssetKind::Diagram, "B", 16, 16, 0, 1)),
            id_b
        );
    }
}
