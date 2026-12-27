use super::{Callback::*, *};
use sha1::{Digest, Sha1};

const GPUI: &str = "dev.gpui.mobile.GpuiActivity";
const PREVIEW: &str = "io.github.mcbsmartboy.mcbtodo.MainActivity";
const PROBE: &str = "io.github.mcbsmartboy.mcbtodo.probe.native13.CallbackActivity";

fn u32_at(data: &[u8], start: usize) -> usize {
    u32::from_le_bytes(data[start..start + 4].try_into().unwrap()) as usize
}

fn next(data: &[u8], index: &mut usize) -> usize {
    let mut result = 0;
    for shift in (0..35).step_by(7) {
        let value = data[*index];
        *index += 1;
        result |= usize::from(value & 127) << shift;
        if value < 128 {
            return result;
        }
    }
    panic!("invalid uleb128")
}

// Check layout independently of the writer and count class bodies. A callback
// with bytecode or any field is a regression even if ART accepts the file.
fn inspect(bytes: &[u8], classes: usize, bodies: usize, native: usize) {
    assert_eq!(&bytes[..8], b"dex\n035\0");
    assert_eq!(u32_at(bytes, 32), bytes.len());
    assert_eq!(&bytes[12..32], &Sha1::digest(&bytes[32..])[..]);
    assert_eq!(
        u32_at(bytes, 8),
        adler2::adler32_slice(&bytes[12..]) as usize
    );
    assert_eq!(u32_at(bytes, 80), 0);
    assert_eq!(u32_at(bytes, 96), classes);
    let map = u32_at(bytes, 52);
    let offsets = (0..u32_at(bytes, map))
        .map(|i| u32_at(bytes, map + 12 + i * 12))
        .collect::<Vec<_>>();
    assert!(offsets.windows(2).all(|w| w[0] < w[1]));
    let (mut directs, mut natives) = (0, 0);
    for i in 0..classes {
        let class = u32_at(bytes, 100) + i * 32;
        assert_eq!(u32_at(bytes, class + 4), 0x11);
        let mut pos = u32_at(bytes, class + 24);
        assert_eq!(next(bytes, &mut pos), 0);
        assert_eq!(next(bytes, &mut pos), 0);
        let direct = next(bytes, &mut pos);
        let indirect = next(bytes, &mut pos);
        for _ in 0..direct {
            next(bytes, &mut pos);
            assert!(matches!(next(bytes, &mut pos), 0x10001 | 0x10008));
            let code = next(bytes, &mut pos);
            assert_ne!(code, 0);
            assert_eq!(code % 4, 0);
            assert!(matches!(u32_at(bytes, code + 12), 4 | 6));
            directs += 1;
        }
        for _ in 0..indirect {
            next(bytes, &mut pos);
            assert!(matches!(next(bytes, &mut pos), 0x101 | 0x104));
            assert_eq!(next(bytes, &mut pos), 0);
            natives += 1;
        }
    }
    assert_eq!((directs, natives), (bodies, native));
}

#[test]
fn only_declared_callbacks_and_constructors() {
    for (class, callbacks, count) in [
        (PROBE, vec![ActivityResult], 1),
        (PREVIEW, vec![ActivityResult, Click, Run], 3),
        (GPUI, vec![ActivityResult, Click], 2),
        (GPUI, vec![ActivityResult, Click, GpuiAccessibility], 7),
        (GPUI, vec![ActivityResult, Click, GpuiIme], 15),
        (
            GPUI,
            vec![ActivityResult, Click, GpuiIme, GpuiAccessibility],
            20,
        ),
    ] {
        let dex = generate(class, &callbacks).unwrap();
        let n = 1
            + 2 * usize::from(callbacks.contains(&GpuiIme))
            + 2 * usize::from(callbacks.contains(&GpuiAccessibility));
        inspect(&dex, n, n, count);
        assert_eq!(
            dex,
            generate(class, &callbacks.into_iter().rev().collect::<Vec<_>>()).unwrap()
        );
        assert!(!dex.windows(7).any(|w| w == b"TestIme"));
        assert!(!dex.windows(11).any(|w| w == b"loadLibrary"));
    }
}

#[test]
fn invalid_requests_are_closed() {
    for input in [
        vec![],
        vec![Click, Click],
        vec![ActivityResult, GpuiIme],
        vec![GpuiAccessibility],
    ] {
        assert!(generate(PREVIEW, &input).is_err());
    }
    assert!(generate("android.app.Activity", &[Click]).is_err());
    assert!(generate("io.github.mcbsmartboy.mcbtodo.imefixture.TestIme", &[Run]).is_err());
}

#[cfg(feature = "ime-fixture")]
#[test]
fn ime_is_a_separate_service() {
    let bytes = generate_test_ime().unwrap();
    inspect(&bytes, 1, 2, 4);
    assert!(bytes.windows(7).any(|s| s == b"TestIme"));
    assert!(!bytes.windows(14).any(|s| s == b"NativeActivity"));
}
