//! Lecture bornée d'un QR-code par `rqrr` (issue #139).
//!
//! `rqrr` n'offre ni délai ni plafond : sur une image couverte de repères (carrés
//! d'angle), il copie l'image pour chaque trio possible et n'en finit pas. Un délai
//! autour de l'appel n'arrêterait pas le fil d'exécution. L'image qui lui est confiée
//! surveille donc elle-même la lecture et l'interrompt, par un déroulement de pile
//! (`resume_unwind`) : ne pas compiler Gedeon avec `panic = "abort"`.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::time::{Duration, Instant};

use image::{GenericImage, GenericImageView, GrayImage, Luma};
use rqrr::{BitGrid, Grid, PreparedImage, SimpleGrid};

/// Durée maximale d'une lecture : une page ordinaire demande une fraction de seconde.
const MAX_TIME: Duration = Duration::from_secs(5);
/// Repères au plus : une page ordinaire en compte quelques dizaines. Borne aussi la
/// mémoire, car `rqrr` dresse la liste de toutes leurs paires.
const MAX_PATTERNS: usize = 200;
/// Accès à l'image entre deux lectures de l'horloge.
const CLOCK_EVERY: u32 = 4096;
/// Valeur que `rqrr` donne aux pixels d'un repère retenu (`PixelColor::CapStone`).
const PATTERN: u8 = 2;

/// Premier code trouvé par `rqrr` pour lequel `read` rend une valeur. `None` aussi si la
/// lecture dépasse les bornes ou si `rqrr` échoue sur cette image.
pub fn find<T>(img: GrayImage, read: impl FnMut(&Grid<SimpleGrid>) -> Option<T>) -> Option<T> {
    find_within(img, MAX_TIME, read)
}

fn find_within<T>(
    img: GrayImage,
    max_time: Duration,
    mut read: impl FnMut(&Grid<SimpleGrid>) -> Option<T>,
) -> Option<T> {
    let guarded = Guarded {
        img,
        deadline: Instant::now() + max_time,
        accesses: Cell::new(0),
        last_put: 0,
        patterns: 0,
    };
    // Rien de ce que la fermeture modifie n'est relu après une interruption.
    catch_unwind(AssertUnwindSafe(|| {
        let mut prepared = PreparedImage::prepare(guarded);
        prepared.detect_grids().into_iter().find_map(|g| {
            let size = g.grid.size();
            read(&Grid::new(SimpleGrid::from_func(size, |x, y| {
                g.grid.bit(y, x)
            })))
        })
    }))
    .ok()
    .flatten()
}

/// Image qui interrompt la lecture au-delà du délai ou du nombre de repères.
struct Guarded {
    img: GrayImage,
    deadline: Instant,
    accesses: Cell<u32>,
    last_put: u8,
    patterns: usize,
}

impl Guarded {
    fn tick(&self) {
        let n = self.accesses.get() + 1;
        if n < CLOCK_EVERY {
            self.accesses.set(n);
        } else {
            self.accesses.set(0);
            self.check_clock();
        }
    }

    fn check_clock(&self) {
        if Instant::now() >= self.deadline {
            stop();
        }
    }
}

/// Interrompt la lecture, sans message d'erreur dans les journaux.
fn stop() -> ! {
    resume_unwind(Box::new("lecture du QR-code interrompue"))
}

impl Clone for Guarded {
    // Une copie de l'image par trio de repères essayé.
    fn clone(&self) -> Self {
        self.check_clock();
        Guarded {
            img: self.img.clone(),
            accesses: self.accesses.clone(),
            ..*self
        }
    }
}

impl GenericImageView for Guarded {
    type Pixel = Luma<u8>;

    // Surveillé aussi : `rqrr` peut chercher longtemps hors de l'image, sans la lire.
    fn dimensions(&self) -> (u32, u32) {
        self.tick();
        self.img.dimensions()
    }

    fn get_pixel(&self, x: u32, y: u32) -> Luma<u8> {
        self.tick();
        *self.img.get_pixel(x, y)
    }
}

impl GenericImage for Guarded {
    fn get_pixel_mut(&mut self, x: u32, y: u32) -> &mut Luma<u8> {
        self.img.get_pixel_mut(x, y)
    }

    fn put_pixel(&mut self, x: u32, y: u32, pixel: Luma<u8>) {
        // Chaque repère est peint d'un trait, après une autre couleur.
        let value = pixel.0[0];
        if value == PATTERN && self.last_put != PATTERN {
            self.patterns += 1;
            if self.patterns > MAX_PATTERNS {
                stop();
            }
        }
        self.last_put = value;
        self.img.put_pixel(x, y, pixel);
    }

    fn blend_pixel(&mut self, x: u32, y: u32, pixel: Luma<u8>) {
        self.put_pixel(x, y, pixel);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Image fictive couverte de carrés d'angle, sans code : `scale` pixels par module.
    pub(crate) fn covered(side: u32, scale: u32) -> GrayImage {
        let ring = |a: u32| a == 0 || a == 6;
        GrayImage::from_fn(side, side, |x, y| {
            let (x, y) = (x / scale % 8, y / scale % 8);
            let dark = x < 7
                && y < 7
                && (ring(x) || ring(y) || (2..5).contains(&x) && (2..5).contains(&y));
            Luma([if dark { 0 } else { 255 }])
        })
    }

    #[test]
    fn trop_de_reperes() {
        // 1 600 repères : arrêt au plafond, bien avant le délai (ici hors d'atteinte).
        let start = Instant::now();
        let found = find_within(covered(960, 3), Duration::from_secs(600), |_| Some(()));
        assert!(found.is_none());
        assert!(start.elapsed() < Duration::from_secs(60));
    }

    #[test]
    fn delai_depasse() {
        // 144 repères : sous le plafond, le délai seul arrête la lecture.
        let start = Instant::now();
        let found = find_within(covered(288, 3), Duration::from_millis(50), |_| None::<()>);
        assert!(found.is_none());
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
