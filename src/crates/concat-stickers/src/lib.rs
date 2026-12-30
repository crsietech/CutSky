// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Concat contributors

//! Advanced AI Sticker Studio backend for Concat.
//!
//! Covers:
//! - Built-in 640+ SVG & animated viral sticker catalog across 31 categories ([`catalog`])
//! - Persistent favorites, recently used, custom stickers, and `.concatpack.json` packs ([`library`])
//! - Offline procedural animation engine with 27 presets & multi-format export ([`procedural`])
//! - Hardware-aware local/cloud AI sticker generation + outline/shadow/cutout post-processing ([`ai`])
//! - Custom Sticker Maker supporting PNG/JPEG/WebP/Animated WebP/GIF/SVG/APNG/Lottie JSON/Video ([`maker`])
//! - Smart transcript & beat-driven sticker suggestions ([`suggestions`])

#![allow(missing_docs)]

pub mod ai;
pub mod catalog;
pub mod library;
pub mod maker;
pub mod procedural;
pub mod remote;
pub mod suggestions;
