//! Repérage de QR-codes que `rqrr` ne trouve pas ou échantillonne mal (issue #136).
//!
//! `rqrr` place les modules d'après les coins du code : sur une page numérisée dont
//! l'avance n'est pas régulière, il se décale au milieu du code. `rxing` s'appuie sur
//! tous les repères internes. Il ne sert ici qu'à relever les modules : le décodage (et
//! le dessin, voir `qrdraw`) reste celui des codes trouvés par `rqrr`.

use std::time::{Duration, Instant};

use rqrr::{Grid, SimpleGrid};
use rxing::common::{BitMatrix, DetectorRXingResult, HybridBinarizer};
use rxing::qrcode::cpp_port::detector::{FindFinderPatterns, GenerateFinderPatternSets, SampleQR};
use rxing::{Binarizer, Luma8LuminanceSource};

/// Minimum size of a module, in pixels: at 250 dpi, those of a QR-bill (46 mm) are at least
/// 3.8 pixels wide. Also rules out the slowest hostile images. Searching for the patterns is
/// not covered by [`MAX_TIME`]: with it, the worst case measured is about 11 seconds per page
/// (16 Mpx filled with patterns of this size).
const MIN_MODULE: u32 = 3;
/// Repères (carrés d'angle) examinés au plus, les plus grands d'abord : une page
/// ordinaire en compte quelques dizaines, une image piégée des dizaines de milliers.
const MAX_PATTERNS: usize = 200;
/// Maximum time spent examining the patterns found, once the search is over.
const MAX_TIME: Duration = Duration::from_secs(5);

/// Premier code de l'image pour lequel `read` rend une valeur.
pub fn find<T>(
    img: image::GrayImage,
    mut read: impl FnMut(&Grid<SimpleGrid>) -> Option<T>,
) -> Option<T> {
    let (w, h) = img.dimensions();
    let source = Luma8LuminanceSource::new(img.into_raw(), w, h).ok()?;
    let binarizer = HybridBinarizer::new(source);
    let bits = binarizer.get_black_matrix().ok()?;
    let start = Instant::now();
    let mut patterns = FindFinderPatterns(bits, true, MIN_MODULE);
    patterns.sort_by_key(|p| std::cmp::Reverse(p.size));
    patterns.truncate(MAX_PATTERNS);
    GenerateFinderPatternSets(&mut patterns)
        .iter()
        .take_while(|_| start.elapsed() < MAX_TIME)
        .filter_map(|set| SampleQR(bits, set).ok())
        .find_map(|found| read(&grid(found.getBits())))
}

fn grid(bits: &BitMatrix) -> Grid<SimpleGrid> {
    Grid::new(SimpleGrid::from_func(bits.width() as usize, |x, y| {
        bits.get(x as u32, y as u32)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_couverte_de_reperes() {
        // Des milliers de carrés d'angle, sans code : examen borné, rien de lu.
        let img = crate::qrguard::tests::covered(960, 3);
        assert!(find(img, |g| g.decode().ok()).is_none());
        // Trop petite pour contenir un code.
        assert!(find(image::GrayImage::new(1, 1), |g| g.decode().ok()).is_none());
    }
}
