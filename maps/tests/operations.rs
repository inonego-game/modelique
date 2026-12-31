/* BLOCK_HEADER_BEGIN =======================================================================
File    : operations.rs
Updated : 2026-12-30

# Description
Each texture operation on the card against its CPU reference, with Vulkan and DirectX 12 forced,
and the same after the device was lost.

# Notes and constraints
Needs a graphics card with every API of the system and fails without; see `skip`. They share the device of the process
and so take turns. The sizes are uneven, and some are large enough to run in pieces.
========================================================================= BLOCK_HEADER_END */

mod reference;
#[path = "../../gpu/tests/skip/mod.rs"]
mod skip;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use modelique_gpu::{Api, Gpu, Purpose, Wanted, open};
use modelique_maps::{
    Content, Error, Image, Layer, Map, Noise, blur, composite, noise, noise_at, pad,
};

use crate::reference::{Over, Plain};

static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

// ------------------------------------------------------------
/// The card opened with each API the system has to offer.
// ------------------------------------------------------------
fn each_card(test: impl Fn(Api, &Arc<Gpu>)) {
    let _turn = turn();

    for &api in skip::APIS {
        let wanted = Wanted {
            api: Some(api),
            ..Default::default()
        };
        match open(Purpose::Computing, wanted) {
            Ok(gpu) => test(api, &gpu),
            Err(
                error @ (modelique_gpu::Error::NoGraphicsCard | modelique_gpu::Error::NoApi(_)),
            ) => skip::missing(&error),
            Err(error) => panic!("{error}"),
        }
    }
}

// ------------------------------------------------------------
/// Numbers from 0 to 1 that are the same on every run.
// ------------------------------------------------------------
fn random(seed: u64) -> impl FnMut() -> f32 {
    let mut state = seed;
    move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 40) as f32 / 16_777_216.0
    }
}

fn scattered(width: u32, height: u32, channels: u32, seed: u64) -> Image {
    let mut image = Image::new(width, height, channels);
    let mut next = random(seed);
    image.data.fill_with(&mut next);
    image
}

// ----------------------------------------------------------------------
/// Covered in blobs, as UV pieces are, with gaps between them.
// ----------------------------------------------------------------------
fn blobs(width: u32, height: u32, seed: u64) -> Image {
    let mut image = Image::new(width, height, 1);
    let mut next = random(seed);

    for _ in 0..(width * height / 900).max(3) {
        let (cx, cy) = (next() * width as f32, next() * height as f32);
        let radius = 3.0 + next() * 12.0;
        for y in 0..height {
            for x in 0..width {
                if (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2) <= radius * radius {
                    image.data[(y * width + x) as usize] = 1.0;
                }
            }
        }
    }

    image
}

// --------------------------------------------------------------------------------
/// Fails when a channel differs by more than `most`, and says by how much
/// each does.
// --------------------------------------------------------------------------------
fn within(what: &str, got: &Image, wanted: &Image, most: f32) {
    assert_eq!(
        (got.width, got.height, got.channels),
        (wanted.width, wanted.height, wanted.channels),
        "{what}"
    );
    let mut worst = vec![0.0f32; got.channels as usize];

    for (texel, (got, wanted)) in got
        .data
        .chunks(worst.len())
        .zip(wanted.data.chunks(worst.len()))
        .enumerate()
    {
        for (channel, (a, b)) in got.iter().zip(wanted).enumerate() {
            let difference = (a - b).abs();
            assert!(
                difference <= most,
                "{what}: texel {texel} channel {channel} is {a} and should be {b}"
            );
            worst[channel] = worst[channel].max(difference);
        }
    }

    eprintln!(
        "{what}: {}x{}x{}, most per channel {worst:?}, allowed {most:e}",
        got.width, got.height, got.channels
    );
}

// --------------------------------------------------------------------------------
/// Whether the value at `index` is alpha: the last channel of two or four.
// --------------------------------------------------------------------------------
fn is_alpha(index: usize, channels: u32) -> bool {
    let channels = channels as usize;
    channels % 2 == 0 && index % channels == channels - 1
}

// --------------------------------------------------------------------------------
/// Makes the left `columns` of an image with alpha fully transparent,
/// colour and all.
// --------------------------------------------------------------------------------
fn clear(image: &mut Image, columns: u32) {
    for (texel, values) in image.data.chunks_mut(image.channels as usize).enumerate() {
        if (texel as u32) % image.width < columns {
            *values.last_mut().expect("a channel") = 0.0;
        }
    }
}

#[test]
fn an_image_comes_back_as_it_went() {
    each_card(|api, gpu| {
        for channels in 1..=4 {
            let image = scattered(37, 11, channels, 1);
            let back = Map::upload(gpu, &image)
                .expect("upload")
                .read()
                .expect("read");
            within(&format!("{api} round trip"), &back, &image, 0.0);
        }
    });
}

#[test]
fn blur_is_near_the_reference() {
    each_card(|api, gpu| {
        for (width, height, channels, sigma) in [
            (131, 77, 1, 0.6),
            (64, 64, 3, 0.0),
            (512, 512, 4, 8.0),
            (9, 5, 4, 6.0),
            (61, 43, 2, 2.0),
        ] {
            let mut image = scattered(width, height, channels, 2);
            // A wide patch with nothing in it, to reach texels that nothing covers at all.
            if channels % 2 == 0 {
                clear(&mut image, width / 2);
            }
            let got = blur(&Map::upload(gpu, &image).expect("upload"), sigma)
                .expect("blur")
                .read()
                .expect("read");
            let wanted = reference::blur(&image, sigma);
            within(
                &format!("{api} blur {sigma}"),
                &got,
                &wanted,
                reference::BLUR_MOST,
            );
        }
    });
}

#[test]
fn noise_is_near_the_reference() {
    each_card(|api, gpu| {
        for (width, height, seed, frequency, octaves) in [
            (131, 77, 7, 0.07, 1),
            (512, 512, 123_456, 0.031, 8),
            (40, 40, 0, 3.7, 16),
        ] {
            let which = Noise {
                seed,
                frequency,
                octaves,
            };
            let got = noise(gpu, width, height, which)
                .expect("noise")
                .read()
                .expect("read");
            let wanted = reference::noise(width, height, which);
            within(
                &format!("{api} noise {octaves} octaves"),
                &got,
                &wanted,
                reference::NOISE_MOST,
            );
        }

        // Points on both sides of zero, as positions on a model are.
        let mut points = scattered(97, 61, 3, 3);
        points.data.iter_mut().for_each(|v| *v = *v * 8.0 - 4.0);
        let which = Noise {
            seed: 9,
            frequency: 2.5,
            octaves: 5,
        };
        let held = Map::upload(gpu, &points).expect("upload");
        let got = noise_at(&held, which).expect("noise").read().expect("read");
        within(
            &format!("{api} noise at points"),
            &got,
            &reference::noise_at(&points, which),
            reference::NOISE_MOST,
        );
    });
}

#[test]
fn noise_stays_from_zero_to_one_and_follows_its_seed() {
    each_card(|_, gpu| {
        let one = Noise {
            seed: 1,
            frequency: 0.1,
            octaves: 4,
        };
        let first = noise(gpu, 64, 64, one)
            .expect("noise")
            .read()
            .expect("read");
        let again = noise(gpu, 64, 64, one)
            .expect("noise")
            .read()
            .expect("read");
        let other = noise(gpu, 64, 64, Noise { seed: 2, ..one })
            .expect("noise")
            .read()
            .expect("read");
        assert!(first.data.iter().all(|value| (0.0..=1.0).contains(value)));
        assert_eq!(first, again);
        assert_ne!(first, other);
    });
}

#[test]
fn layers_are_near_the_reference() {
    each_card(|api, gpu| {
        for channels in 1..=4 {
            let (width, height) = (203, 119);
            let mut base = scattered(width, height, channels, 4);
            let mut paint = scattered(width, height, channels, 5);

            // Some texels with nothing in them, to reach the case where nothing covers at all.
            if channels % 2 == 0 {
                for image in [&mut base, &mut paint] {
                    image
                        .data
                        .chunks_mut(channels as usize)
                        .step_by(7)
                        .for_each(|texel| texel[channels as usize - 1] = 0.0);
                }
            }

            let mask = scattered(width, height, 1, 6);
            let fill = [0.2, 0.9, 0.4, 0.7];
            let held = |image: &Image| Map::upload(gpu, image).expect("upload");
            let (under, held_paint, held_mask) = (held(&base), held(&paint), held(&mask));
            let layers = [
                Layer {
                    content: Content::Map(&held_paint),
                    mask: None,
                    opacity: 1.0,
                },
                Layer {
                    content: Content::Fill(fill),
                    mask: Some(&held_mask),
                    opacity: 0.6,
                },
                Layer {
                    content: Content::Map(&held_paint),
                    mask: Some(&held_mask),
                    opacity: 0.35,
                },
            ];
            let plain = [
                Plain {
                    over: Over::Image(&paint),
                    mask: None,
                    opacity: 1.0,
                },
                Plain {
                    over: Over::Value(fill),
                    mask: Some(&mask),
                    opacity: 0.6,
                },
                Plain {
                    over: Over::Image(&paint),
                    mask: Some(&mask),
                    opacity: 0.35,
                },
            ];

            let got = composite(&under, &layers)
                .expect("layers")
                .read()
                .expect("read");
            let wanted = reference::composite(&base, &plain);
            within(
                &format!("{api} layers"),
                &got,
                &wanted,
                reference::COMPOSITE_MOST,
            );
            within(
                &format!("{api} base left alone"),
                &under.read().expect("read"),
                &base,
                0.0,
            );
        }
    });
}

#[test]
fn padding_is_the_reference() {
    each_card(|api, gpu| {
        for (width, height, channels, padding) in [
            (131, 77, 4, 8),
            (64, 48, 1, 0),
            (90, 70, 3, 40),
            (1024, 600, 4, 64),
        ] {
            let image = scattered(width, height, channels, 7);
            let coverage = blobs(width, height, 8);
            let held = |image: &Image| Map::upload(gpu, image).expect("upload");
            let got = pad(&held(&image), &held(&coverage), padding)
                .expect("padding")
                .read()
                .expect("read");
            let wanted = reference::pad(&image, &coverage, padding);
            within(
                &format!("{api} padding {padding}"),
                &got,
                &wanted,
                reference::PADDING_MOST,
            );
        }
    });
}

#[test]
fn srgb_is_near_the_reference() {
    each_card(|api, gpu| {
        for channels in 1..=4u32 {
            // Every byte value in every channel, and a count of bytes that is not a multiple of four.
            let (width, height) = (259, 3);
            let bytes: Vec<u8> = (0..width * height * channels)
                .map(|i| (i / channels % 256) as u8)
                .collect();
            let held = Map::from_srgb8(gpu, width, height, channels, &bytes).expect("decode");
            let got = held.read().expect("read");
            let mut wanted = Image::new(width, height, channels);
            for (i, (value, &byte)) in wanted.data.iter_mut().zip(&bytes).enumerate() {
                *value = reference::decode(byte, is_alpha(i, channels));
            }
            within(
                &format!("{api} from sRGB"),
                &got,
                &wanted,
                reference::DECODE_MOST,
            );
            assert_eq!(
                held.to_srgb8().expect("encode"),
                bytes,
                "{api}: bytes do not come back"
            );

            let values = scattered(301, 207, channels, 9);
            let stored = Map::upload(gpu, &values)
                .expect("upload")
                .to_srgb8()
                .expect("encode");
            let mut worst = 0;
            for (i, (&value, &byte)) in values.data.iter().zip(&stored).enumerate() {
                let expected = reference::encode(value, is_alpha(i, channels));
                worst = worst.max(byte.abs_diff(expected));
            }
            assert_eq!(stored.len(), values.data.len());
            assert!(
                worst <= reference::ENCODE_MOST,
                "{api} to sRGB differs by {worst}"
            );
            eprintln!(
                "{api} to sRGB, {channels} channels: most {worst}, allowed {}",
                reference::ENCODE_MOST
            );
        }
    });
}

#[test]
fn a_lost_device_fails_its_maps_and_the_next_one_works() {
    each_card(|api, gpu| {
        let image = scattered(33, 33, 4, 10);
        let held = Map::upload(gpu, &image).expect("upload");
        gpu.lose();
        assert!(
            matches!(
                blur(&held, 2.0),
                Err(Error::Gpu(modelique_gpu::Error::Lost(_)))
            ),
            "{api}"
        );

        let next = open(
            Purpose::Computing,
            Wanted {
                api: Some(api),
                ..Default::default()
            },
        )
        .expect("opens again");
        let again = Map::upload(&next, &image).expect("upload");
        let got = blur(&again, 2.0).expect("blur").read().expect("read");
        within(
            &format!("{api} blur after a loss"),
            &got,
            &reference::blur(&image, 2.0),
            reference::BLUR_MOST,
        );

        // A map of the old device cannot be mixed with one of the new.
        let mixed = composite(
            &again,
            &[Layer {
                content: Content::Map(&held),
                mask: None,
                opacity: 1.0,
            }],
        );
        assert!(matches!(mixed, Err(Error::Input(_))), "{api}");
    });
}

#[test]
fn wrong_input_is_refused() {
    each_card(|_, gpu| {
        let map = |w, h, c| Map::upload(gpu, &Image::new(w, h, c)).expect("upload");
        let (four, one, small) = (map(8, 8, 4), map(8, 8, 1), map(4, 8, 1));
        let refused = |result: Result<Map, Error>| match result {
            Err(Error::Input(why)) => eprintln!("refused: {why}"),
            other => panic!("expected a refusal, got {:?}", other.map(|_| ())),
        };

        assert!(Map::upload(gpu, &Image::new(0, 8, 1)).is_err());
        assert!(Map::upload(gpu, &Image::new(8, 8, 5)).is_err());
        refused(blur(&one, -1.0));
        refused(blur(&one, f32::NAN));
        refused(noise_at(
            &four,
            Noise {
                seed: 0,
                frequency: 1.0,
                octaves: 1,
            },
        ));
        refused(noise(
            gpu,
            8,
            8,
            Noise {
                seed: 0,
                frequency: 0.0,
                octaves: 1,
            },
        ));
        refused(pad(&four, &small, 4));
        refused(pad(&four, &four, 4));
        refused(composite(
            &four,
            &[Layer {
                content: Content::Map(&one),
                mask: None,
                opacity: 1.0,
            }],
        ));
        refused(composite(
            &four,
            &[Layer {
                content: Content::Fill([0.0; 4]),
                mask: Some(&small),
                opacity: 1.0,
            }],
        ));
    });
}

// ----------------------------------------------------------------------
/// What is transparent lends no colour: a red dot blurred stays red,
/// and laid over white it has no dark rim.
// ----------------------------------------------------------------------
#[test]
fn a_blurred_layer_keeps_its_colour() {
    each_card(|api, gpu| {
        for channels in [2u32, 4] {
            let last = channels as usize - 1;
            // Black and transparent, but for one opaque texel of colour 1, 0, 0 (or grey 1).
            let mut dot = Image::new(9, 1, channels);
            dot.data[4 * channels as usize] = 1.0;
            dot.data[4 * channels as usize + last] = 1.0;
            let soft = blur(&Map::upload(gpu, &dot).expect("upload"), 1.0).expect("blur");

            let middle = soft.read().expect("read").data[4 * channels as usize..][..=last].to_vec();
            assert!((middle[0] - 1.0).abs() < 1e-5, "{api}: {middle:?}");
            assert!((0.3..0.5).contains(&middle[last]), "{api}: {middle:?}");

            let mut white = Image::new(9, 1, channels);
            white.data.fill(1.0);
            let layer = Layer {
                content: Content::Map(&soft),
                mask: None,
                opacity: 1.0,
            };
            let under = Map::upload(gpu, &white).expect("upload");
            let over = composite(&under, &[layer])
                .expect("layers")
                .read()
                .expect("read");
            // The first channel of the layer is 1 as the white under it is, so no texel may get darker.
            let darkest = over
                .data
                .chunks(channels as usize)
                .fold(1.0f32, |least, texel| least.min(texel[0]));
            assert!(darkest > 1.0 - 1e-5, "{api}: {darkest}");
        }
    });
}

#[test]
fn the_alpha_of_grey_is_not_colour() {
    each_card(|api, gpu| {
        let held = Map::from_srgb8(gpu, 1, 1, 2, &[128, 128]).expect("decode");
        let values = held.read().expect("read").data;
        assert!(
            (values[0] - reference::decode(128, false)).abs() < 1e-5,
            "{api}: {values:?}"
        );
        assert!(
            (values[1] - 128.0 / 255.0).abs() < 1e-5,
            "{api}: {values:?}"
        );

        // A layer of grey that is fully transparent changes nothing.
        let map = |data: Vec<f32>| {
            let image = Image {
                width: 1,
                height: 1,
                channels: 2,
                data,
            };
            Map::upload(gpu, &image).expect("upload")
        };
        let (under, clear) = (map(vec![0.2, 1.0]), map(vec![0.9, 0.0]));
        let layer = Layer {
            content: Content::Map(&clear),
            mask: None,
            opacity: 1.0,
        };
        let over = composite(&under, &[layer])
            .expect("layers")
            .read()
            .expect("read");
        assert_eq!(over.data, [0.2, 1.0], "{api}");
    });
}
