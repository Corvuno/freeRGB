//! The client against a simulated OpenRGB server over a real loopback socket.
use freergb_core::{Frame, Rgb};
use freergb_device_api::RgbDevice;
use freergb_openrgb::link::LinkError;
use freergb_openrgb::sim::{controller, Event, Server};
use freergb_openrgb::{wire, Link, OpenRgbDevice, Snapshot};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

fn connect(server: &Server) -> Link {
    Link::connect(server.address(), &AtomicBool::new(false)).unwrap()
}

fn wait<T>(mut ready: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn device(link: &Link, snapshot: &Snapshot, at: usize) -> OpenRgbDevice {
    let mut d = OpenRgbDevice::new(
        snapshot.entries[at].clone(),
        snapshot.generation,
        link.handle(),
    );
    d.connect().unwrap();
    d
}

#[test]
fn every_version_lists_controllers_and_receives_colours() {
    // 6 stands for OpenRGB 1.0, which answers with a newer version than ours.
    for offered in [0, 1, 2, 3, 4, 5, 6] {
        let server = Server::start(offered, vec![controller("RAM", 2), controller("GPU", 3)]);
        let link = connect(&server);
        assert_eq!(link.version(), offered.min(wire::VERSION));
        let list = link.snapshot().unwrap();
        assert_eq!(list.entries[1].controller.name, "GPU");
        let mut gpu = device(&link, &list, 1);
        gpu.push_frame(&Frame::solid(3, Rgb::new(1, 2, 3))).unwrap();
        let events = wait(|| Some(server.events()).filter(|e| e.len() == 2));
        assert_eq!(
            events,
            [
                Event::CustomMode { index: 1 },
                Event::Colors {
                    index: 1,
                    colors: vec![[1, 2, 3]; 3]
                }
            ]
        );
        assert_eq!(server.client_names(), ["freeRGB"]);
    }
}

#[test]
fn equal_frames_are_sent_once_and_the_last_fast_frame_arrives() {
    let server = Server::start(5, vec![controller("Strip", 1)]);
    let link = connect(&server);
    let mut d = device(&link, &link.snapshot().unwrap(), 0);
    for _ in 0..5 {
        d.push_frame(&Frame::solid(1, Rgb::RED)).unwrap();
    }
    // Sent faster than allowed: intermediate frames may drop, the last may not.
    for v in 1..=50 {
        d.push_frame(&Frame::solid(1, Rgb::new(0, 0, v))).unwrap();
    }
    wait(|| {
        d.poll().unwrap();
        (server.controllers()[0].colors == [[0, 0, 50]]).then_some(())
    });
    assert!(server.events().len() < 20, "{:?}", server.events());
}

#[test]
fn previous_mode_and_colours_come_back_before_the_link_closes() {
    let mut direct = controller("Direct before", 1);
    direct.active_mode = 1;
    direct.colors = vec![[7, 8, 9]];
    let mut saving = controller("Saving", 1);
    saving.modes[0].flags |= wire::MODE_AUTOMATIC_SAVE;
    let server = Server::start(5, vec![controller("Rainbow", 1), direct, saving]);
    let link = connect(&server);
    let list = link.snapshot().unwrap();
    let mut devices: Vec<_> = (0..3).map(|i| device(&link, &list, i)).collect();
    // Never took over: nothing to restore.
    device(&link, &list, 0).disconnect(None).unwrap();
    for d in &mut devices {
        d.push_frame(&Frame::solid(1, Rgb::GREEN)).unwrap();
    }
    wait(|| (server.events().len() == 6).then_some(()));
    server.clear_events();
    for d in &mut devices {
        d.disconnect(None).unwrap();
    }
    drop(link);
    let events = wait(|| Some(server.events()).filter(|e| e.len() == 3));
    assert_eq!(
        events,
        [
            Event::Mode {
                index: 0,
                mode: 0,
                name: "Rainbow".into()
            },
            Event::Mode {
                index: 1,
                mode: 1,
                name: "Direct".into()
            },
            Event::Colors {
                index: 1,
                colors: vec![[7, 8, 9]]
            },
        ]
    );
}

#[test]
fn a_moved_controller_never_gets_colours_meant_for_another() {
    let (a, b) = (controller("A", 1), controller("B", 1));
    let server = Server::start(5, vec![a.clone(), b.clone()]);
    let link = connect(&server);
    let list = link.snapshot().unwrap();
    let mut old_b = device(&link, &list, 1);
    old_b.push_frame(&Frame::solid(1, Rgb::RED)).unwrap();
    wait(|| (server.events().len() == 2).then_some(()));

    server.set_controllers(vec![b, a]);
    let new = wait(|| link.snapshot().filter(|s| s.generation != list.generation));
    server.clear_events();
    assert!(old_b
        .push_frame(&Frame::solid(1, Rgb::GREEN))
        .unwrap_err()
        .is_gone());
    old_b.disconnect(None).unwrap();
    assert_eq!(
        new.entries[0].id, list.entries[1].id,
        "ids follow the device"
    );
    let mut new_b = device(&link, &new, 0);
    new_b.push_frame(&Frame::solid(1, Rgb::BLUE)).unwrap();
    let events = wait(|| Some(server.events()).filter(|e| e.len() == 2));
    assert_eq!(events[0], Event::CustomMode { index: 0 });
}

#[test]
fn an_announcement_without_changes_keeps_devices_working() {
    let server = Server::start(5, vec![controller("A", 1)]);
    let link = connect(&server);
    let list = link.snapshot().unwrap();
    let mut d = device(&link, &list, 0);
    d.push_frame(&Frame::solid(1, Rgb::RED)).unwrap();
    wait(|| (server.events().len() == 2).then_some(()));
    let reads = server.reads();
    server.announce();
    server.announce();
    wait(|| (server.reads() > reads).then_some(()));
    let again = wait(|| link.snapshot());
    assert_eq!(again.generation, list.generation);
    // Mode and colours differ now, but the state to restore is the first one.
    assert_eq!(again.entries[0].baseline.mode, 0);
    d.push_frame(&Frame::solid(1, Rgb::BLUE)).unwrap();
    wait(|| {
        d.poll().unwrap();
        (server.controllers()[0].colors == [[0, 0, 255]]).then_some(())
    });
}

#[test]
fn closed_hung_and_missing_servers_are_reported() {
    let server = Server::start(5, vec![controller("A", 1)]);
    let address = server.address();
    let link = connect(&server);
    let mut d = device(&link, &link.snapshot().unwrap(), 0);
    drop(server);
    wait(|| link.error());
    assert!(d.poll().unwrap_err().is_gone());
    assert!(matches!(
        Link::connect(address, &AtomicBool::new(false)),
        Err(LinkError::Unreachable(_))
    ));

    let hung = Server::start(5, vec![controller("A", 1)]);
    let link = connect(&hung);
    hung.hang();
    assert_eq!(wait(|| link.error()), LinkError::Timeout);
}

#[test]
fn version_0_notices_a_new_controller_without_announcement() {
    let server = Server::start(0, vec![controller("A", 1)]);
    let link = connect(&server);
    server.set_controllers(vec![controller("A", 1), controller("A", 1)]);
    let list = wait(|| link.snapshot().filter(|s| s.entries.len() == 2));
    assert_ne!(list.entries[0].id, list.entries[1].id);
}
