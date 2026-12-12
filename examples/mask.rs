// Masque binaire (pixels clairs) d'une zone : x y w h fichiers...
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (x, y, w, h): (u32, u32, u32, u32) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap(), a[4].parse().unwrap());
    let mut masks = vec![];
    for f in &a[5..] {
        let img = image::open(f).unwrap().to_rgba8();
        let mut m = vec![];
        for yy in y..y + h {
            for xx in x..x + w {
                let p = img.get_pixel(xx, yy).0;
                m.push(p[0].max(p[1]).max(p[2]) > 150);
            }
        }
        masks.push(m);
    }
    for (i, m) in masks.iter().enumerate() {
        let agree = m.iter().zip(&masks[0]).filter(|(a, b)| a == b).count() as f32 / m.len() as f32;
        let on = m.iter().filter(|v| **v).count();
        println!("{} : clairs {on}, accord avec le 1er {:.3}", i, agree);
    }
    for row in masks[0].chunks(w as usize) {
        println!("{}", row.iter().map(|b| if *b { '#' } else { '.' }).collect::<String>());
    }
}
