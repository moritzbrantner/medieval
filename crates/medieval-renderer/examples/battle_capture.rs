//! Draws battles without a window: pictures for review and frame times for
//! `docs/TACTICAL-PERFORMANCE.md`. Run `scripts/fetch-kits.sh && node scripts/stage-battle-kits.mjs` first.
//!
//! ```sh
//! cargo run --release -p medieval-renderer --example battle_capture -- <directory> [scene ...]
//! cargo run --release -p medieval-renderer --example battle_capture -- --bench
//! ```

use std::{io::BufWriter, path::Path, time::Instant};

use medieval_core::{
    BattlePoint, BattleSide, BattlefieldLocation, Facing, FlatBattlefield, Formation,
    MovementOrder, SiegeEngineKind, SiegeEngineSetup, SiegeEngineTarget, SiegeProfile,
    TacticalBattle, TacticalUnit, UnitKind,
};
use medieval_renderer::{
    ArtPack, BattleRenderSnapshot, Camera3d, GpuBattleRenderer, RenderQuality, RenderViewState,
    wanted_features,
};

#[path = "../../medieval-core/tests/support/tactical_scenarios.rs"]
#[allow(dead_code)]
mod tactical_scenarios;
use tactical_scenarios::Scenario;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SIZE: (u32, u32) = (1_920, 1_080);

fn unit(kind: UnitKind, side: BattleSide, number: u32, x: u32, y: u32) -> TacticalUnit {
    let (soldiers, formation, speed) = match kind {
        UnitKind::Levy => (120, Formation::Line { files: 30 }, 380),
        UnitKind::Spearmen => (110, Formation::Line { files: 28 }, 450),
        UnitKind::Archers => (80, Formation::Line { files: 24 }, 420),
        UnitKind::Knights => (44, Formation::Column { files: 12 }, 850),
    };
    let name = if side == BattleSide::Attacker {
        "a"
    } else {
        "d"
    };
    let unit = TacticalUnit::new(
        format!("{name}{number}"),
        side,
        soldiers,
        BattlePoint::new(x, y),
        formation,
        speed,
    )
    .with_unit_kind(kind)
    .with_facing(if side == BattleSide::Attacker {
        Facing::east()
    } else {
        Facing::west()
    });
    if kind == UnitKind::Archers {
        unit.with_attack_range_mm(25_000)
    } else {
        unit
    }
}

/// The browser sandbox's battle with one battalion of every kind.
fn muster(location: BattlefieldLocation) -> TacticalBattle {
    let kinds = [
        UnitKind::Levy,
        UnitKind::Spearmen,
        UnitKind::Archers,
        UnitKind::Knights,
    ];
    let mut units = Vec::new();
    for (side, x) in [
        (BattleSide::Attacker, 16_000),
        (BattleSide::Defender, 83_000),
    ] {
        for (index, kind) in (0..).zip(kinds) {
            units.push(unit(kind, side, index, x, 20_000 + index * 20_000));
        }
    }
    let field = FlatBattlefield::new(100_000, 100_000);
    if location == BattlefieldLocation::MountainPass {
        TacticalBattle::deploy_siege_at_location(field, units, location)
    } else {
        TacticalBattle::deploy_at_location(field, units, location)
    }
    .expect("the review battle is legal")
    .start()
}

/// A siege with a ram on its way to the gate and a catapult at work on it.
fn works(profile: SiegeProfile) -> TacticalBattle {
    let units = vec![
        unit(UnitKind::Levy, BattleSide::Attacker, 0, 30_000, 50_000),
        unit(UnitKind::Spearmen, BattleSide::Attacker, 1, 17_000, 36_000),
        unit(UnitKind::Archers, BattleSide::Attacker, 2, 30_000, 66_000),
        unit(UnitKind::Spearmen, BattleSide::Defender, 0, 80_000, 45_000),
        unit(UnitKind::Archers, BattleSide::Defender, 1, 80_000, 60_000),
    ];
    let mut battle = TacticalBattle::deploy_siege_with_engines(
        FlatBattlefield::new(100_000, 100_000),
        units,
        BattlefieldLocation::MountainPass,
        profile,
        vec![
            SiegeEngineSetup {
                crew_unit_id: "a0".to_owned(),
                kind: SiegeEngineKind::BatteringRam,
            },
            SiegeEngineSetup {
                crew_unit_id: "a1".to_owned(),
                kind: SiegeEngineKind::Catapult,
            },
        ],
    )
    .expect("the review siege is legal")
    .start();
    battle.issue_ram_order("a0").unwrap();
    battle
        .issue_siege_engine_fire_order("a1", SiegeEngineTarget::Gate)
        .unwrap();
    battle
}

/// A levy that has its ladders at the palisade and goes over it.
fn escalade() -> TacticalBattle {
    let mut battle = TacticalBattle::deploy_siege_with_profile(
        FlatBattlefield::new(100_000, 100_000),
        vec![
            unit(UnitKind::Levy, BattleSide::Attacker, 0, 30_000, 25_000),
            unit(UnitKind::Spearmen, BattleSide::Defender, 0, 86_000, 70_000),
        ],
        BattlefieldLocation::ForestClearing,
        SiegeProfile::PalisadeV1,
    )
    .expect("the review siege is legal")
    .start();
    battle
        .issue_ladder_order("a0", BattlePoint::new(50_000, 25_000))
        .unwrap();
    while battle.siege_ladders().unwrap_or_default().is_empty() {
        battle.advance_ticks(1);
    }
    battle
        .issue_move_order(MovementOrder {
            unit_id: "a0".to_owned(),
            destination: BattlePoint::new(66_000, 25_000),
        })
        .unwrap();
    battle
}

struct View {
    x: f32,
    z: f32,
    /// How many times nearer than the whole field.
    zoom: f32,
}

struct Scene {
    name: &'static str,
    battle: TacticalBattle,
    ticks: u32,
    view: Option<View>,
    selected: &'static [&'static str],
}

fn scenes() -> Vec<Scene> {
    let engage = |mut battle: TacticalBattle, pairs: &[(&str, &str)]| {
        for (left, right) in pairs {
            battle.issue_engagement_order(left, right).unwrap();
            battle.issue_engagement_order(right, left).unwrap();
        }
        battle
    };
    let field = |zoom, x, z| Some(View { x, z, zoom });
    let forest = || muster(BattlefieldLocation::ForestClearing);
    let river = || muster(BattlefieldLocation::RiverFord);
    let pass = || muster(BattlefieldLocation::MountainPass);
    let all = [("a0", "d0"), ("a1", "d1"), ("a2", "d2"), ("a3", "d3")];
    vec![
        Scene {
            name: "forest",
            battle: forest(),
            ticks: 0,
            view: None,
            selected: &[],
        },
        Scene {
            name: "river",
            battle: river(),
            ticks: 0,
            view: None,
            selected: &["a1"],
        },
        Scene {
            name: "siege",
            battle: pass(),
            ticks: 0,
            view: None,
            selected: &[],
        },
        Scene {
            name: "ranks",
            battle: forest(),
            ticks: 0,
            view: field(9.0, 16_000.0, 42_000.0),
            selected: &[],
        },
        Scene {
            name: "knights",
            battle: forest(),
            ticks: 0,
            view: field(11.0, 16_000.0, 80_000.0),
            selected: &[],
        },
        Scene {
            name: "archers",
            battle: engage(forest(), &all),
            ticks: 100,
            view: field(9.0, 36_000.0, 60_000.0),
            selected: &[],
        },
        Scene {
            name: "melee",
            battle: engage(forest(), &all),
            ticks: 160,
            view: field(7.0, 50_000.0, 42_000.0),
            selected: &[],
        },
        Scene {
            name: "aftermath",
            battle: engage(forest(), &all),
            ticks: 700,
            view: field(6.0, 50_000.0, 42_000.0),
            selected: &[],
        },
        Scene {
            name: "charge",
            battle: engage(forest(), &all),
            ticks: 26,
            view: field(8.0, 36_000.0, 80_000.0),
            selected: &[],
        },
        Scene {
            name: "clash",
            battle: engage(forest(), &all),
            ticks: 56,
            view: field(8.0, 60_000.0, 81_000.0),
            selected: &["a3"],
        },
        Scene {
            name: "rout",
            battle: engage(forest(), &all),
            ticks: 1_100,
            view: field(2.6, 50_000.0, 50_000.0),
            selected: &[],
        },
        Scene {
            name: "gate",
            battle: pass(),
            ticks: 0,
            view: field(6.0, 50_000.0, 52_000.0),
            selected: &[],
        },
        Scene {
            name: "ram",
            battle: works(SiegeProfile::StoneWallsV1),
            ticks: 95,
            view: field(9.0, 45_000.0, 50_000.0),
            selected: &[],
        },
        Scene {
            name: "catapult",
            battle: works(SiegeProfile::StoneWallsV1),
            ticks: 104,
            view: field(9.0, 15_000.0, 37_000.0),
            selected: &[],
        },
        Scene {
            name: "breach",
            battle: works(SiegeProfile::StoneWallsV1),
            ticks: 330,
            view: field(9.0, 51_000.0, 51_000.0),
            selected: &[],
        },
        Scene {
            name: "palisade",
            battle: works(SiegeProfile::PalisadeV1),
            ticks: 0,
            view: field(7.0, 50_000.0, 60_000.0),
            selected: &[],
        },
        Scene {
            name: "ladders",
            battle: escalade(),
            ticks: 90,
            view: field(8.0, 50_000.0, 26_000.0),
            selected: &[],
        },
        Scene {
            name: "deploy",
            battle: pass().into_deployment().expect("a legal layout"),
            ticks: 0,
            view: field(1.6, 50_000.0, 50_000.0),
            selected: &["a1"],
        },
        Scene {
            name: "ford",
            battle: river(),
            ticks: 0,
            view: field(5.0, 42_000.0, 50_000.0),
            selected: &[],
        },
        Scene {
            name: "wood",
            battle: forest(),
            ticks: 0,
            view: field(5.0, 20_000.0, 22_000.0),
            selected: &[],
        },
        Scene {
            name: "large",
            battle: Scenario::Large.build(),
            ticks: 60,
            view: field(4.5, 50_000.0, 80_000.0),
            selected: &[],
        },
    ]
}

fn view_state(scene: &Scene) -> RenderViewState {
    let field = scene.battle.battlefield();
    let mut state = RenderViewState::fit(field);
    if let Some(view) = &scene.view {
        let mut camera = Camera3d::fit(field);
        camera.pan_ground(
            field,
            view.x - camera.target_x_mm(),
            view.z - camera.target_z_mm(),
        );
        camera.dolly(field, view.zoom);
        state.camera = camera;
    }
    for unit in scene.selected {
        state = state.with_selected(*unit);
    }
    state
}

struct Studio {
    device: wgpu::Device,
    queue: wgpu::Queue,
    texture: wgpu::Texture,
    quality: RenderQuality,
}

impl Studio {
    fn open() -> Self {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .expect("a GPU adapter");
        eprintln!("drawing on {}", adapter.get_info().name);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wanted_features(adapter.features()),
            ..Default::default()
        }))
        .expect("a GPU device");
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("battle capture"),
            size: wgpu::Extent3d {
                width: SIZE.0,
                height: SIZE.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self {
            device,
            queue,
            texture,
            quality: RenderQuality::for_adapter(&adapter.get_info()),
        }
    }

    fn renderer(&self) -> GpuBattleRenderer {
        let mut renderer = GpuBattleRenderer::new(&self.device, &self.queue, FORMAT, self.quality);
        for pack in ArtPack::ALL {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../web")
                .join(pack.path());
            let tar = std::fs::read(&path).expect("staged battle kits");
            renderer.load(pack, &tar).expect("a battle kit pack");
        }
        renderer
    }

    fn draw(
        &self,
        renderer: &mut GpuBattleRenderer,
        snapshot: &BattleRenderSnapshot,
        seconds: f32,
    ) {
        renderer.upload_snapshot(snapshot, seconds);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let view = self.texture.create_view(&Default::default());
        renderer.render(&mut encoder, &view, GpuBattleRenderer::CLEAR_COLOR);
        self.queue.submit([encoder.finish()]);
    }

    fn wait(&self) {
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the GPU finishes");
    }

    fn save(&self, path: &Path) {
        let row = (SIZE.0 * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("battle capture read-back"),
            size: u64::from(row * SIZE.1),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(SIZE.1),
                },
            },
            self.texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.wait();
        let mapped = buffer.slice(..).get_mapped_range().expect("mapped");
        let pixels: Vec<u8> = mapped
            .chunks(row as usize)
            .flat_map(|line| line[..SIZE.0 as usize * 4].iter().copied())
            .collect();
        let file = BufWriter::new(std::fs::File::create(path).expect("a writable directory"));
        let mut encoder = png::Encoder::new(file, SIZE.0, SIZE.1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&pixels))
            .expect("the picture is written");
    }
}

/// Draws the battle at 60 frames a second up to its tick.
fn play(studio: &Studio, renderer: &mut GpuBattleRenderer, scene: &mut Scene) {
    let frames = scene.ticks * 3 + 1;
    for frame in 0..frames {
        if frame > 0 && frame % 3 == 0 {
            scene.battle.advance_ticks(1);
        }
        let view = view_state(scene).with_tick_share((frame % 3) as f32 / 3.0);
        let snapshot = BattleRenderSnapshot::capture(&scene.battle, &view);
        studio.draw(renderer, &snapshot, frame as f32 / 60.0);
        if frame % 30 == 0 {
            studio.wait();
        }
    }
    studio.wait();
}

fn bench(studio: &Studio) {
    const FRAMES: u32 = 240;
    for (name, scenario, zoom) in [
        (
            "large, near",
            Scenario::Large,
            Some((50_000.0, 80_000.0, 4.5)),
        ),
        ("large, whole field", Scenario::Large, None),
        ("dense melee, whole field", Scenario::DenseMelee, None),
    ] {
        let mut scene = Scene {
            name: "bench",
            battle: scenario.build(),
            ticks: 0,
            view: zoom.map(|(x, z, zoom)| View { x, z, zoom }),
            selected: &[],
        };
        let mut renderer = studio.renderer();
        let view = view_state(&scene);
        let mut cpu = Vec::new();
        let mut whole = Vec::new();
        for frame in 0..FRAMES + 60 {
            if frame % 3 == 0 {
                scene.battle.advance_ticks(1);
            }
            let started = Instant::now();
            let snapshot = BattleRenderSnapshot::capture(&scene.battle, &view);
            studio.draw(&mut renderer, &snapshot, frame as f32 / 60.0);
            let submitted = started.elapsed();
            studio.wait();
            if frame >= 60 {
                cpu.push(submitted.as_secs_f64() * 1e3);
                whole.push(started.elapsed().as_secs_f64() * 1e3);
            }
        }
        for times in [&mut cpu, &mut whole] {
            times.sort_by(f64::total_cmp);
        }
        let soldiers: u32 = scene
            .battle
            .units()
            .iter()
            .map(|unit| u32::from(unit.soldiers()))
            .sum();
        println!(
            "{name}: {soldiers} soldiers, CPU {:.2} ms, frame {:.2} ms (p95 {:.2})",
            cpu[cpu.len() / 2],
            whole[whole.len() / 2],
            whole[whole.len() * 95 / 100],
        );
    }
}

/// What a crowd shares and what each frame takes, from one soldier to a mass battle.
fn crowd(studio: &Studio) {
    let one = |soldiers| {
        let unit = TacticalUnit::new(
            "a",
            BattleSide::Attacker,
            soldiers,
            BattlePoint::new(50_000, 80_000),
            Formation::Line { files: 28 },
            450,
        )
        .with_unit_kind(UnitKind::Spearmen);
        TacticalBattle::new(FlatBattlefield::new(100_000, 100_000), vec![unit])
            .expect("one unit")
            .start()
    };
    for (name, battle, zoom) in [
        ("one soldier", one(1), 9.0),
        ("one formation", one(110), 9.0),
        ("mass battle", Scenario::Large.build(), 1.0),
    ] {
        let mut scene = Scene {
            name: "crowd",
            battle,
            ticks: 2,
            view: Some(View {
                x: 50_000.0,
                z: if zoom > 1.0 { 80_000.0 } else { 50_000.0 },
                zoom,
            }),
            selected: &[],
        };
        let mut renderer = studio.renderer();
        play(studio, &mut renderer, &mut scene);
        println!("{name}: {:?}", renderer.soldier_cost());
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let studio = Studio::open();
    match arguments.split_first() {
        Some((first, _)) if first == "--bench" => {
            crowd(&studio);
            bench(&studio);
        }
        Some((directory, wanted)) => {
            std::fs::create_dir_all(directory).expect("a writable directory");
            for mut scene in scenes() {
                if !wanted.is_empty() && !wanted.iter().any(|name| name == scene.name) {
                    continue;
                }
                let mut renderer = studio.renderer();
                play(&studio, &mut renderer, &mut scene);
                let path = Path::new(directory).join(format!("{}.png", scene.name));
                studio.save(&path);
                println!("{}: {:?}", path.display(), renderer.soldiers());
            }
        }
        None => eprintln!("usage: battle_capture <directory> [scene ...] | --bench"),
    }
}
