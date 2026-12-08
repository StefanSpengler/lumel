//! Object queries: which object covers each pixel, and for every object how
//! much of it the camera sees, how much is hidden behind things in front,
//! where it sits on screen and how much of it the sun reaches. This turns
//! "can the player see the key?" into numbers. It uses the same triangle
//! setup and fill as the picture, so the counts match what `render` draws
//! (before anti-aliasing). In a scene with point lights and spotlights it
//! also says how many the view shades and which reach a pixel.

use super::geometry::TriangleList;
use super::parallel;
use super::raster;
use super::shadow::ShadowMap;
use super::target::{split_bands, Band};
use crate::camera::Camera;
use crate::math::{Aabb, Vec3};
use crate::scene::Scene;

/// Sun amount (0 to 255) from which a pixel counts as sunlit.
const SUNLIT: u32 = 128;

/// What the camera sees of one object.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectReport {
    pub index: usize,
    /// Its name, or "object N".
    pub name: String,
    /// World box at the inspected time (`None` for an empty mesh).
    pub bounds: Option<Aabb>,
    /// Pixels where this object is the nearest thing.
    pub visible_pixels: usize,
    /// Pixels it would cover if nothing stood in front of it.
    pub unblocked_pixels: usize,
    /// Visible pixels the sun reaches (not in shadow, facing the sun).
    pub sunlit_pixels: usize,
    /// Smallest rectangle around its visible pixels: x0, y0, x1, y1
    /// (inclusive), in window pixels (a pane's start at its viewport's corner).
    pub screen_box: Option<[usize; 4]>,
}

impl ObjectReport {
    /// Share of the object hidden behind other things, 0 to 1 (0 when it is off screen).
    pub fn blocked(&self) -> f32 {
        if self.unblocked_pixels == 0 {
            0.0
        } else {
            1.0 - self.visible_pixels as f32 / self.unblocked_pixels as f32
        }
    }

    /// Share of its visible pixels the sun reaches, 0 to 1.
    pub fn sunlit(&self) -> f32 {
        if self.visible_pixels == 0 {
            0.0
        } else {
            self.sunlit_pixels as f32 / self.visible_pixels as f32
        }
    }
}

/// What one pixel shows.
#[derive(Clone, Debug, PartialEq)]
pub struct PixelReport {
    pub object: usize,
    /// Meters from the camera.
    pub distance: f32,
    /// The world point the pixel shows.
    pub point: Vec3,
    pub sunlit: bool,
    /// The point lights and spotlights that reach the point: name and light
    /// there (see `LightGrid::reaching`), in scene order.
    pub lights: Vec<(String, f32)>,
}

/// The point lights and spotlights of the inspected view (a scene with some).
pub struct ViewLights {
    /// Lights whose range reaches into the view (at most `MAX_VIEW_LIGHTS`).
    pub in_view: usize,
    /// Lights in view left out past `MAX_VIEW_LIGHTS`.
    pub left_out: usize,
    /// Clusters that had more than `MAX_CLUSTER_LIGHTS` lights.
    pub full_clusters: usize,
    pub(crate) grid: super::clusters::LightGrid,
    /// The shadowed spots' tiles (empty with shadows off).
    pub(crate) spots: super::spot_shadows::SpotShadows,
    pub(crate) names: Vec<String>,
}

/// The result of `Renderer::inspect`.
pub struct Inspection {
    pub width: usize,
    pub height: usize,
    /// One report per object, in `scene.objects` order.
    pub objects: Vec<ObjectReport>,
    /// Per pixel: object index + 1 above the low 8 bits (0 = nothing), sun amount in the low 8 bits.
    ids: Vec<u32>,
    depth: Vec<f32>,
    camera: Camera,
    /// Where the inspected camera's picture starts in the window (its viewport's top-left pixel).
    pub origin: (usize, usize),
    /// Its lights, if the scene has any.
    pub lights: Option<ViewLights>,
}

impl Inspection {
    /// What window pixel (x, y) shows, or `None` for sky or a pixel outside the camera's picture.
    pub fn at(&self, x: usize, y: usize) -> Option<PixelReport> {
        let (x, y) = (x.checked_sub(self.origin.0)?, y.checked_sub(self.origin.1)?);
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = y * self.width + x;
        let object = (self.ids[i] >> 8).checked_sub(1)? as usize;
        let cam = &self.camera;
        let (ndc_x, ndc_y) =
            ((x as f32 + 0.5) / self.width as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / self.height as f32 * 2.0);
        let (from, dir) = cam.ray(self.width as f32 / self.height as f32, ndc_x, ndc_y);
        // Undo the depth mapping to get the distance along the view axis.
        let along_view = cam.depth_distance(self.depth[i]);
        let distance = along_view / dir.dot(cam.forward()).max(1e-6);
        let point = from + dir * distance;
        let lights = self.lights.as_ref().map_or(Vec::new(), |l| {
            l.grid.reaching(point, &l.spots).into_iter().map(|(i, k)| (l.names[i as usize].clone(), k)).collect()
        });
        Some(PixelReport { object, distance, point, sunlit: self.ids[i] & 0xff >= SUNLIT, lights })
    }
}

/// Inspects `scene` at `time` through `camera`. `list` must already hold the
/// camera's triangles; `shadow` is `None` when shadows are off (then only
/// facing away from the sun counts as unlit). With the sun off nothing is sunlit.
pub(crate) fn inspect(
    scene: &Scene,
    camera: &Camera,
    time: f32,
    list: &TriangleList,
    shadow: Option<&ShadowMap>,
    (width, height): (usize, usize),
    threads: usize,
) -> Inspection {
    let mut ids = vec![0u32; width * height];
    let mut depth = vec![f32::INFINITY; width * height];

    // Nearest object per pixel, with how much sun reaches that spot.
    // A sun that is off (`sun off`: no sunlight) lights nothing. A model's
    // drawn parts count as the model object itself (`scene::model`).
    let (sun_dir, sun_on) = (scene.env.sun_dir, scene.env.sun_color != crate::math::Vec3::ZERO);
    let owner: Vec<usize> = (0..scene.objects.len()).map(|i| scene.owner(i)).collect();
    let owner = &owner;
    let bands = split_bands(width, height, Some(&mut ids), &mut depth, threads);
    parallel::run_each(bands, threads, |mut band| {
        for t in &list.triangles {
            raster::fill(&mut band, t, |f| {
                let n = f.normal.normalize();
                let sun =
                    if sun_on && n.dot(sun_dir) > 0.0 { shadow.map_or(1.0, |s| s.sample(f.world, n)) } else { 0.0 };
                ((owner[t.object] as u32 + 1) << 8) | (sun.clamp(0.0, 1.0) * 255.0).round() as u32
            });
        }
    });

    let mut objects: Vec<ObjectReport> = (0..scene.objects.len())
        .map(|index| ObjectReport {
            index,
            name: scene.label(index),
            bounds: scene.object_bounds(index, time),
            visible_pixels: 0,
            unblocked_pixels: 0,
            sunlit_pixels: 0,
            screen_box: None,
        })
        .collect();
    for (i, &id) in ids.iter().enumerate() {
        let Some(object) = (id >> 8).checked_sub(1) else { continue };
        let report = &mut objects[object as usize];
        let (x, y) = (i % width, i / width);
        report.visible_pixels += 1;
        report.sunlit_pixels += usize::from(id & 0xff >= SUNLIT);
        let b = report.screen_box.get_or_insert([x, y, x, y]);
        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }

    // Each object drawn alone, to see how much of it the others hide.
    let alone = parallel::run_each((0..objects.len()).collect(), threads, |index| {
        coverage_alone(list, |object| owner[object] == index, width, height)
    });
    for (report, unblocked) in objects.iter_mut().zip(alone) {
        report.unblocked_pixels = unblocked;
    }
    Inspection { width, height, objects, ids, depth, camera: *camera, origin: (0, 0), lights: None }
}

/// Pixels an object covers when its triangles (those whose object `mine`
/// accepts) are drawn with nothing else. Only the rows they touch are allocated.
fn coverage_alone(list: &TriangleList, mine: impl Fn(usize) -> bool, width: usize, image_height: usize) -> usize {
    let mine: Vec<_> = list.triangles.iter().filter(|t| mine(t.object)).collect();
    let (Some(y0), Some(y1)) = (mine.iter().map(|t| t.y0).min(), mine.iter().map(|t| t.y1).max()) else { return 0 };
    let mut depth = vec![f32::INFINITY; (y1 - y0) * width];
    let mut band = Band { width, image_height, y0, y1, color: None, depth: &mut depth };
    for t in mine {
        raster::fill(&mut band, t, |_| 0);
    }
    depth.iter().filter(|d| d.is_finite()).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Mesh;
    use crate::render::geometry::Cull;
    use crate::scene::{Material, Object};

    /// A big box at z = -3 in front of a small one at z = -6, both left of the
    /// centre line, seen from the origin.
    fn two_boxes() -> Scene {
        let mut s = Scene::default();
        let cube = s.add_mesh(Mesh::cube(1.0));
        s.add(Object::new(cube, Material::matte(Vec3::ONE)).named("near").at(-0.5, 0.0, -3.0));
        s.add(Object::new(cube, Material::matte(Vec3::ONE)).named("far").at(-0.5, 0.0, -6.0));
        s.add(Object::new(cube, Material::matte(Vec3::ONE)).named("behind me").at(0.0, 0.0, 5.0));
        s
    }

    fn run(scene: &Scene) -> Inspection {
        let cam = Camera::new(Vec3::ZERO);
        let (w, h) = (80, 60);
        let mut list = TriangleList::default();
        list.begin(cam.projection(w as f32 / h as f32) * cam.view(), w, h, Cull::Back);
        let models: Vec<_> = scene.objects.iter().map(|o| o.model_matrix(0.0)).collect();
        list.add_scene(scene, &models, |_| true);
        inspect(scene, &cam, 0.0, &list, None, (w, h), 3)
    }

    #[test]
    fn hidden_and_off_screen_objects_are_reported_as_such() {
        let r = run(&two_boxes());
        let (near, far, behind) = (&r.objects[0], &r.objects[1], &r.objects[2]);
        assert_eq!(near.name, "near");
        assert!(near.visible_pixels > 100 && near.blocked() == 0.0, "{near:?}");
        assert_eq!(near.sunlit(), 1.0, "its front faces the default sun and nothing casts shadows");
        assert_eq!(far.visible_pixels, 0, "the near box covers the far one completely");
        assert!(far.unblocked_pixels > 20 && far.blocked() == 1.0, "{far:?}");
        assert_eq!((behind.visible_pixels, behind.unblocked_pixels, behind.screen_box), (0, 0, None));
        let mut dark = two_boxes();
        dark.env.sun_color = Vec3::ZERO;
        assert_eq!(run(&dark).objects[0].sunlit(), 0.0, "with the sun off nothing is sunlit");
    }

    #[test]
    fn screen_box_and_pixel_lookup_agree() {
        let r = run(&two_boxes());
        let [x0, y0, x1, y1] = r.objects[0].screen_box.unwrap();
        assert!(x0 < x1 && y0 < y1 && x1 < 40, "box is left of the centre: {:?}", r.objects[0].screen_box);
        let hit = r.at((x0 + x1) / 2, (y0 + y1) / 2).unwrap();
        assert_eq!(hit.object, 0);
        assert!((hit.point.z + 2.5).abs() < 0.02, "the front face is at z = -2.5: {:?}", hit.point);
        assert!((hit.distance - hit.point.length()).abs() < 1e-3, "camera sits at the origin");
        assert!(r.at(79, 0).is_none(), "top-right corner is empty");
        assert!(r.at(500, 0).is_none(), "outside the image");
    }

    #[test]
    fn visible_pixels_add_up_to_the_covered_pixels() {
        let r = run(&two_boxes());
        let covered = (0..r.height)
            .flat_map(|y| (0..r.width).map(move |x| (x, y)))
            .filter(|&(x, y)| r.at(x, y).is_some())
            .count();
        assert_eq!(r.objects.iter().map(|o| o.visible_pixels).sum::<usize>(), covered);
    }
}
