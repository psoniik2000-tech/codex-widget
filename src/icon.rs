pub fn icon_pixels() -> Vec<u8> {
    let mut pixels = vec![];
    for y in 0..32i32 {
        for x in 0..32i32 {
            let line = ((x - 6 - (y - 15).abs()).abs() <= 2 && (7..=23).contains(&y))
                || ((16..=25).contains(&x) && (20..=23).contains(&y));
            pixels.extend(if line {
                [13, 34, 27, 255]
            } else if (x - 16).pow(2) + (y - 16).pow(2) <= 240 {
                [126, 235, 179, 255]
            } else {
                [0, 0, 0, 0]
            });
        }
    }
    pixels
}
