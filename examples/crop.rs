fn main() {
    let a: Vec<String> = std::env::args().collect();
    let img = image::open(&a[1]).unwrap();
    println!("{}x{}", img.width(), img.height());
    let (x, y, w, h, s): (u32, u32, u32, u32, u32) = (a[2].parse().unwrap(), a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap(), a[7].parse().unwrap());
    let c = img.crop_imm(x, y, w, h).resize(w * s, h * s, image::imageops::FilterType::Nearest);
    c.save(&a[6]).unwrap();
}
