//! Kitty graphics against the real library.
//!
//! libghostty-vt is native code, so these tests are skipped under Miri.

#![cfg(not(miri))]

use vt::{
    ImageFormat, ImageLayer, KittyPlacementKind, RenderState, Size, Terminal, TerminalOptions,
};

fn terminal(cols: u16, rows: u16) -> Terminal {
    Terminal::new(TerminalOptions {
        size: Size::new(cols, rows, 9, 18),
        ..TerminalOptions::default()
    })
    .expect("terminal")
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let word = (first << 16) | (second << 8) | third;
        out.push(ALPHABET[(word >> 18) as usize & 63] as char);
        out.push(ALPHABET[(word >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(word >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[word as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[test]
fn a_raw_rgba_image_is_stored_and_placed() {
    let mut t = terminal(10, 5);
    let pixels = [255, 0, 0, 255].repeat(4);
    // a=T transmits and displays; f=32 is RGBA, s/v are the image size in
    // pixels, c/r are the cells it covers, z=-1 puts it under the text, and
    // q=2 suppresses the reply.
    let command = format!(
        "\x1b[2;3H\x1b_Ga=T,f=32,s=2,v=2,c=2,r=2,i=7,z=-1,q=2;{}\x1b\\",
        base64(&pixels)
    );
    t.write(command.as_bytes());

    let graphics = t.graphics().expect("graphics").expect("storage");
    assert!(graphics.generation().expect("generation") > 0);

    let image = graphics.image(7).expect("image");
    assert_eq!(image.width().expect("width"), 2);
    assert_eq!(image.height().expect("height"), 2);
    assert_eq!(image.format().expect("format"), ImageFormat::Rgba);
    assert_eq!(image.pixels().expect("pixels"), pixels);

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    state.begin_images().expect("begin images");
    let placement = state
        .next_image()
        .expect("next image")
        .expect("one placement");
    assert_eq!(placement.image_id, 7);
    assert_eq!(placement.layer, ImageLayer::BelowText);
    assert_eq!(placement.viewport_col, 2);
    assert_eq!(placement.viewport_row, 1);
    assert_eq!((placement.grid_cols, placement.grid_rows), (2, 2));
    assert_eq!((placement.pixel_width, placement.pixel_height), (18, 36));
    assert_eq!((placement.source_width, placement.source_height), (2, 2));
    assert!(
        state.next_image().expect("next image").is_none(),
        "a second placement appeared"
    );
}

#[test]
fn a_png_image_is_decoded_to_rgba() {
    // A 1x1 red PNG, encoded here so the test does not carry a binary asset.
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer
            .write_image_data(&[255, 0, 0, 255])
            .expect("png data");
    }

    let mut t = terminal(10, 5);
    let command = format!(
        "\x1b[2;3H\x1b_Ga=T,f=100,s=1,v=1,i=9,q=2;{}\x1b\\",
        base64(&png)
    );
    t.write(command.as_bytes());

    let graphics = t.graphics().expect("graphics").expect("storage");
    let image = graphics.image(9).expect("the PNG was rejected");
    assert_eq!(image.format().expect("format"), ImageFormat::Rgba);
    assert_eq!(image.width().expect("width"), 1);
    assert_eq!(image.height().expect("height"), 1);
    assert_eq!(image.pixels().expect("pixels"), [255, 0, 0, 255]);
}

#[test]
fn a_gray_png_is_expanded_to_rgba() {
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 1, 1);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(&[90]).expect("png data");
    }

    let mut t = terminal(10, 5);
    let command = format!("\x1b_Ga=T,f=100,s=1,v=1,i=11,q=2;{}\x1b\\", base64(&png));
    t.write(command.as_bytes());

    let graphics = t.graphics().expect("graphics").expect("storage");
    let image = graphics.image(11).expect("the PNG was rejected");
    assert_eq!(image.format().expect("format"), ImageFormat::Rgba);
    assert_eq!(image.pixels().expect("pixels"), [90, 90, 90, 255]);
}

#[test]
fn an_animation_advances_and_changes_the_image_generation() {
    let mut t = terminal(10, 5);
    let red = base64(&[255, 0, 0, 255]);
    let blue = base64(&[0, 0, 255, 255]);
    // A red first frame, a blue second frame that shows for 40 ms, the first
    // frame's 30 ms duration, then loop playback; q=2 suppresses replies.
    let commands = format!(
        "\x1b_Ga=T,f=32,s=1,v=1,i=2,q=2;{red}\x1b\\\
         \x1b_Ga=f,f=32,s=1,v=1,i=2,z=40,q=2;{blue}\x1b\\\
         \x1b_Ga=a,i=2,r=1,z=30,q=2\x1b\\\
         \x1b_Ga=a,i=2,s=3,q=2\x1b\\"
    );
    t.write(commands.as_bytes());

    let playing = {
        let mut graphics = t.graphics().expect("graphics").expect("storage");
        graphics.animation_tick(0).expect("tick")
    };
    assert!(playing.is_some(), "the animation was not playing");

    // The tick invalidates the image handle, so look it up again.
    let before = {
        let graphics = t.graphics().expect("graphics").expect("storage");
        graphics
            .image(2)
            .expect("image")
            .generation()
            .expect("generation")
    };
    {
        let mut graphics = t.graphics().expect("graphics").expect("storage");
        graphics.animation_tick(60).expect("tick");
    }
    let after = {
        let graphics = t.graphics().expect("graphics").expect("storage");
        graphics
            .image(2)
            .expect("image")
            .generation()
            .expect("generation")
    };
    assert_ne!(
        before, after,
        "the animation did not move to a new frame at 60 ms"
    );
}

#[test]
fn a_truecolor_placeholder_grid_resolves_a_wide_image_id() {
    // pi-tui/omp renders composer image chips with Kitty's Unicode
    // placeholders: the image is transmitted once under a random 24-bit id,
    // a virtual placement follows, and the grid cells carry U+10EEEE with
    // the id in the foreground color, the placement id in the underline
    // color, and row/column combining marks. Its SGR uses truecolor and
    // colon-form underline colors (`58:2::r:g:b`).
    let id = 0x10E976_u32;
    let placement = 1_u32;
    let pixels = base64(&[255, 0, 0, 255].repeat(25));
    let row_marks = [0x0305_u32, 0x030d];
    let col_marks = [0x0305_u32, 0x030d, 0x030e, 0x0310, 0x0312];

    let mut t = terminal(20, 6);
    let mut command = format!("\x1b_Ga=t,f=32,s=5,v=5,i={id},q=2;{pixels}\x1b\\");
    command.push_str(&format!(
        "\x1b_Ga=p,U=1,q=2,i={id},p={placement},c=5,r=2\x1b\\"
    ));
    command.push_str("\x1b[2;3H");
    for (row, row_mark) in row_marks.into_iter().enumerate() {
        if row > 0 {
            command.push_str("\x1b[1B\x1b[3G");
        }
        command.push_str(&format!(
            "\x1b[38;2;{};{};{};58:2::0:0:{placement}m",
            (id >> 16) & 0xff,
            (id >> 8) & 0xff,
            id & 0xff
        ));
        for col_mark in col_marks {
            command.push('\u{10EEEE}');
            command.push(char::from_u32(row_mark).expect("row mark"));
            command.push(char::from_u32(col_mark).expect("col mark"));
        }
        command.push_str("\x1b[39;59m");
    }
    t.write(command.as_bytes());

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    state.begin_images().expect("begin images");
    let mut rows = Vec::new();
    while let Some(p) = state.next_image().expect("next image") {
        assert_eq!(p.image_id, id);
        assert_eq!(p.kitty_placement_id, placement);
        assert_eq!(p.kitty_kind, KittyPlacementKind::Virtual);
        rows.push((p.viewport_col, p.viewport_row, p.grid_cols, p.grid_rows));
    }
    assert_eq!(rows, vec![(2, 1, 5, 1), (2, 2, 5, 1)]);
}

#[test]
fn an_rgb_png_gets_an_opaque_alpha_channel() {
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 1, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(&[10, 20, 30]).expect("png data");
    }

    let mut t = terminal(10, 5);
    let command = format!("\x1b_Ga=T,f=100,s=1,v=1,i=12,q=2;{}\x1b\\", base64(&png));
    t.write(command.as_bytes());

    let graphics = t.graphics().expect("graphics").expect("storage");
    let image = graphics.image(12).expect("the PNG was rejected");
    assert_eq!(image.format().expect("format"), ImageFormat::Rgba);
    assert_eq!(image.pixels().expect("pixels"), [10, 20, 30, 255]);
}
