//! Object queries: which object covers each pixel, and for every object how
//! much of it the camera sees, how much is hidden behind things in front,
//! where it sits on screen and how much of it the sun reaches. This turns
//! "can the player see the key?" into numbers. It uses the same triangle
//! setup and fill as the picture, so the counts match what `render` draws
//! (before anti-aliasing). In a scene with point lights and spotlights it
//! also says how many the view shades and which reach a pixel.
//!
//! See-through objects (opacity below 1, `translucent`) hide nothing: what
//! is behind one counts as seen. Their own `visible_pixels` are the pixels
//! where they are in front of the nearest opaque thing (or the sky), counted
//! for each alone, as each shows there; a pixel's report names the opaque
//! thing it shows and, in `through`, the see-through objects in front of it,
//! nearest first. An object with opacity 0 is not drawn, so it is never seen.

use super::geometry::TriangleList;
use super::parallel;
use super::raster::{self, Fragment, ScreenTriangle};
use super::sun_shadows::SunShadows;
use super::surface::{self, Surface};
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
    /// Pixels where this object is the nearest opaque thing or, for a
    /// see-through one, where it is in front of the nearest opaque thing.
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
    /// The see-through objects in front of the point, nearest first.
    pub through: Vec<usize>,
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
    /// The see-through objects' triangles (front faces), and each object's owner.
    glass: Vec<ScreenTriangle>,
    owner: Vec<usize>,
}

impl Inspection {
    /// Whether the view has see-through objects (a pixel report then lists `through`).
    pub fn has_see_through(&self) -> bool {
        !self.glass.is_empty()
    }

    /// The see-through objects in front of window pixel (x, y)'s opaque
    /// surface (or the sky), nearest first (empty outside the picture).
    pub fn through(&self, x: usize, y: usize) -> Vec<usize> {
        let (Some(x), Some(y)) = (x.checked_sub(self.origin.0), y.checked_sub(self.origin.1)) else {
            return Vec::new();
        };
        if x >= self.width || y >= self.height || self.glass.is_empty() {
            return Vec::new();
        }
        let behind = &self.depth[y * self.width..(y + 1) * self.width];
        let mut row = behind.to_vec();
        let mut hits: Vec<(f32, usize)> = Vec::new();
        for t in self.glass.iter().filter(|t| (t.x0..t.x1).contains(&x) && (t.y0..t.y1).contains(&y)) {
            row[x] = behind[x];
            let mut band =
                Band { width: self.width, image_height: self.height, y0: y, y1: y + 1, color: None, depth: &mut row };
            raster::fill(&mut band, t, |_| 0);
            if row[x] < behind[x] {
                hits.push((row[x], self.owner[t.object]));
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut seen: Vec<usize> = Vec::new();
        for (_, o) in hits {
            if !seen.contains(&o) {
                seen.push(o);
            }
        }
        seen
    }

    /// What window pixel (x, y) shows, or `None` for sky or a pixel outside the camera's picture.
    pub fn at(&self, x: usize, y: usize) -> Option<PixelReport> {
        let through = self.through(x, y);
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
        Some(PixelReport { object, distance, point, sunlit: self.ids[i] & 0xff >= SUNLIT, lights, through })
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
    shadow: Option<&SunShadows>,
    (width, height): (usize, usize),
    threads: usize,
) -> Inspection {
    let mut ids = vec![0u32; width * height];
    let mut depth = vec![f32::INFINITY; width * height];

    // Nearest object per pixel, with how much sun reaches that spot.
    // A sun that is off (`sun off`: no sunlight) lights nothing. A model's
    // drawn parts count as the model object itself (`scene::model`).
    let (sun_dir, sun_on) = (scene.env.sun_dir, scene.env.sun_color != crate::math::Vec3::ZERO);
    let sun = |f: &Fragment| {
        let n = f.normal.normalize();
        let sun = if sun_on && n.dot(sun_dir) > 0.0 { shadow.map_or(1.0, |s| s.sample(f.world, n)) } else { 0.0 };
        (sun.clamp(0.0, 1.0) * 255.0).round() as u32
    };
    let owner: Vec<usize> = (0..scene.objects.len()).map(|i| scene.owner(i)).collect();
    let owner = &owner;
    // See-through objects hide nothing; an object with opacity 0 is not drawn.
    let see = |o: usize| scene.objects[o].translucent();
    let drawn = |o: usize| scene.objects[o].opacity > 0.0;
    // A cutout counts only where its image keeps it, as the picture draws it.
    let surfaces = super::surfaces(scene, time);
    let cut = |o: usize| surfaces.get(o).and_then(Option::as_ref).filter(|s| s.cut().is_some());
    let glass: Vec<ScreenTriangle> = list.iter().filter(|t| see(t.object) && drawn(t.object)).cloned().collect();
    let bands = split_bands(width, height, Some(&mut ids), &mut depth, threads);
    parallel::run_each(bands, threads, |mut band| {
        for (t, uvs) in list.iter_with_uvs().filter(|(t, _)| !see(t.object)) {
            fill_kept(&mut band, (t, uvs), cut(t.object), |f| ((owner[t.object] as u32 + 1) << 8) | sun(f));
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

    // A see-through object shows where it is in front of the opaque picture.
    let mut glassy: Vec<usize> = glass.iter().map(|t| owner[t.object]).collect();
    glassy.sort_unstable();
    glassy.dedup();
    let fronts = parallel::run_each(glassy.clone(), threads, |index| {
        let mine: Vec<_> = list
            .iter_with_uvs()
            .filter(|(t, _)| see(t.object) && drawn(t.object) && owner[t.object] == index)
            .collect();
        in_front(&mine, &depth, (width, height), (&sun, &cut))
    });
    for (index, (visible, sunlit, screen_box)) in glassy.into_iter().zip(fronts) {
        let report = &mut objects[index];
        report.visible_pixels += visible;
        report.sunlit_pixels += sunlit;
        if let Some([x0, y0, x1, y1]) = screen_box {
            let b = report.screen_box.get_or_insert([x0, y0, x1, y1]);
            *b = [b[0].min(x0), b[1].min(y0), b[2].max(x1), b[3].max(y1)];
        }
    }

    // Each object drawn alone, to see how much of it the others hide.
    let alone = parallel::run_each((0..objects.len()).collect(), threads, |index| {
        coverage_alone(list, (|object| owner[object] == index && drawn(object), &cut), width, height)
    });
    for (report, unblocked) in objects.iter_mut().zip(alone) {
        report.unblocked_pixels = unblocked;
    }
    let owner = owner.clone();
    Inspection { width, height, objects, ids, depth, camera: *camera, origin: (0, 0), lights: None, glass, owner }
}

/// Fills `t` (with its corner UVs) into `band`: through its alpha test when
/// it is part of cutout `cut`, as `draw_view` draws it, else whole.
fn fill_kept<P>(
    band: &mut Band<P>,
    (t, uvs): (&ScreenTriangle, Option<&[[f32; 2]; 3]>),
    cut: Option<&Surface>,
    mut shade: impl FnMut(&Fragment) -> P,
) {
    match cut {
        Some(s) => {
            let uvs = if s.uv { uvs } else { None };
            raster::fill_cutout(
                band,
                t,
                uvs,
                |lane| surface::keeps(s, lane),
                |lanes| lanes.each_ref().map(|l| shade(&Fragment { world: l.world, normal: l.normal })),
            )
        }
        None => raster::fill(band, t, shade),
    };
}

/// Where triangles `tris` (one see-through object) are in front of the
/// opaque `depth`: pixel count, sunlit count and screen box.
fn in_front<'s, 'a: 's>(
    tris: &[(&ScreenTriangle, Option<&[[f32; 2]; 3]>)],
    depth: &[f32],
    (width, image_height): (usize, usize),
    (sun, cut): (&impl Fn(&Fragment) -> u32, &impl Fn(usize) -> Option<&'s Surface<'a>>),
) -> (usize, usize, Option<[usize; 4]>) {
    let (Some(y0), Some(y1)) = (tris.iter().map(|t| t.0.y0).min(), tris.iter().map(|t| t.0.y1).max()) else {
        return (0, 0, None);
    };
    let behind = &depth[y0 * width..y1 * width];
    let mut near = behind.to_vec();
    let mut sunny = vec![0u32; near.len()];
    let mut band = Band { width, image_height, y0, y1, color: Some(&mut sunny), depth: &mut near };
    for &(t, uvs) in tris {
        fill_kept(&mut band, (t, uvs), cut(t.object), sun);
    }
    let (mut visible, mut sunlit, mut screen_box) = (0, 0, None::<[usize; 4]>);
    for (i, _) in near.iter().zip(behind).enumerate().filter(|(_, (n, b))| n < b) {
        let (x, y) = (i % width, y0 + i / width);
        visible += 1;
        sunlit += usize::from(sunny[i] >= SUNLIT);
        let b = screen_box.get_or_insert([x, y, x, y]);
        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    (visible, sunlit, screen_box)
}

/// Pixels an object covers when its triangles (those whose object `mine`
/// accepts) are drawn with nothing else. Only the rows they touch are allocated.
fn coverage_alone<'s, 'a: 's>(
    list: &TriangleList,
    (mine, cut): (impl Fn(usize) -> bool, &impl Fn(usize) -> Option<&'s Surface<'a>>),
    width: usize,
    image_height: usize,
) -> usize {
    let mine: Vec<_> = list.iter_with_uvs().filter(|(t, _)| mine(t.object)).collect();
    let (Some(y0), Some(y1)) = (mine.iter().map(|t| t.0.y0).min(), mine.iter().map(|t| t.0.y1).max()) else {
        return 0;
    };
    let mut depth = vec![f32::INFINITY; (y1 - y0) * width];
    let mut band = Band { width, image_height, y0, y1, color: None, depth: &mut depth };
    for (t, uvs) in mine {
        fill_kept(&mut band, (t, uvs), cut(t.object), |_| 0u32);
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
    fn see_through_objects_hide_nothing_and_are_listed_in_front() {
        let mut s = two_boxes();
        s.objects[0].opacity = 0.5;
        let cube = s.objects[0].mesh;
        s.add(Object::new(cube, Material::matte(Vec3::ONE)).named("ghost").at(-0.5, 0.0, -1.5));
        s.objects[3].opacity = 0.0;
        let r = run(&s);
        let (near, far, ghost) = (&r.objects[0], &r.objects[1], &r.objects[3]);
        assert!(far.visible_pixels > 20 && far.blocked() == 0.0, "the far box shows through the near one: {far:?}");
        assert_eq!(near.visible_pixels, near.unblocked_pixels, "nothing opaque stands in front: {near:?}");
        assert_eq!((ghost.visible_pixels, ghost.unblocked_pixels), (0, 0), "opacity 0 is not drawn");
        let [x0, y0, x1, y1] = far.screen_box.unwrap();
        let (x, y) = ((x0 + x1) / 2, (y0 + y1) / 2);
        let hit = r.at(x, y).unwrap();
        assert_eq!((hit.object, hit.through), (1, vec![0]), "the far box, seen through the near one");
        let [x0, y0, ..] = near.screen_box.unwrap();
        let sky = (x0..r.width).find(|&x| r.at(x, y0).is_none() && !r.through(x, y0).is_empty());
        assert!(sky.is_some(), "the near box also shows in front of the sky");
        assert!(r.has_see_through() && !run(&two_boxes()).has_see_through());
        assert!(run(&two_boxes()).at(x, y).unwrap().through.is_empty());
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
