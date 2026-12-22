use super::*;
#[cfg(unix)]
use open_deveco_core::{EmulatorFoldState as Fold, EmulatorSensor as Sensor};

#[test]
fn bridge_does_not_infer_gnss_from_a_connected_sensor() {
    let p = gpx::Point {
        latitude: 1.,
        longitude: -2.,
        altitude: None,
    };
    for status in [
        "",
        "gnss=1(ready=0,seq=0,lat=1,lon=-2) sensor=1(accel_ready=1,seq=20)",
        "gnss=1(ready=1,seq=9,lat=1,lon=2)",
        "gnss=1(ready=1,seq=0,lat=1,lon=-2)",
    ] {
        assert!(!guest::check_gps(status, p, 0));
    }
    let delivered = "gnss=1(ready=1,seq=9,lat=1,lon=-2)";
    assert!(guest::check_gps(delivered, p, 8));
    assert!(!guest::check_gps(delivered, p, 9));
}

#[cfg(unix)]
#[test]
fn qemu_controls_follow_the_owned_guest_and_require_confirmed_changes() {
    use std::{net::TcpStream, os::unix::fs::PermissionsExt};

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let hdc = root.join("mock hdc");
    fs::write(&hdc,r#"#!/bin/sh
set -eu
[ "$1 $2 $3" = "-t 127.0.0.1:12003 shell" ] || exit 1
shift 3
cd "$(dirname "$0")"
printf '%s\n' "$*" >> commands
case "$1" in
param) [ -f denied ] && echo false || echo true ;;
hidumper)
    [ "$3" = "DisplayManagerService" ] || exit 1
    case "$5" in
    -h) printf '%s\n' '-motion |sensor' '-y |unfold' '-p |fold' ;;
    -a) printf 'Rotation: %s\nDisplayFoldStatus: %s\nVirtualWidth: 640\nVirtualHeight: 920\n' "$(cat angle)" "$(cat fold)" ;;
    -motion,*) echo "${5#-motion,}" > angle ;;
    -p) echo FOLDED > fold ;;
    -y) echo 'The arguments are illegal' ;;
    esac ;;
cat) [ "$2" = "/data/service/el1/public/qemu_sensor_state.json" ] &&
    echo '{"accelConnected":true,"gyro":[0,0,0],"magnetic":[1,2,3],"accelSeq":1,"accel":[0.2,9.8,0]}' ;;
/vendor/bin/qemu-hw-bridge)
    [ "$2" = "--cmd" ] && [ ! -f denied ] || exit 1
    case "$3" in
    STATUS)
        echo "OK STATUS gnss=$(cat fix) sensor=1(accel_ready=1,seq=1,light=$(cat light),prox=2,baro=1013.25) thermal=26.5C camera=bars net=online(wlan0=up,lat=0ms)" ;;
    CAMERA|GYRO|MAGNETIC|PROXIMITY|BAROMETER|THERMAL) echo "OK $3 $4" ;;
    NETWORK) echo "OK NETWORK mode=online wlan0=up latency=250ms seq=1" ;;
    GPS)
        [ "$4" = "1,-2,8" ] || exit 1
        echo "1(ready=1,seq=10,lat=1.0000,lon=-2.0000)" > fix
        echo "OK GPS 1.000000,-2.000000,8.00 seq=0" ;;
    LIGHT)
        if [ "$4" != "77" ]; then echo "$4" > light; fi
        echo "OK LIGHT $4" ;;
    ACCEL)
        n=$(cat n)
        echo "$((n+1))" > n
        echo "$4" > axes
        echo "OK ACCEL $4 seq=$n" ;;
    esac ;;
*) exit 1 ;;
esac
"#).unwrap();
    fs::set_permissions(&hdc, fs::Permissions::from_mode(0o755)).unwrap();
    for (name, value) in [
        ("angle", "0"),
        ("fold", "EXPAND"),
        ("light", "320.0"),
        ("n", "2"),
        ("fix", "0(ready=0,seq=0,lat=0.0000,lon=0.0000)"),
    ] {
        fs::write(root.join(name), value).unwrap();
    }

    // Complete only the existing monitor handshake. These guest controls
    // must use HDC, never QMP commands for synthetic hardware.
    let listener = qmp::listen(&mut Command::new("unused")).unwrap();
    let mut peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    peer.write_all(b"{\"QMP\":{}}\n{\"return\":{},\"id\":1}\n")
        .unwrap();
    let monitor = qmp::Monitor::accept(listener, || false).unwrap();
    let closed = Arc::new(AtomicBool::new(false));
    let mut session = Session::new(hdc, 12003, None, Some(monitor), None, closed.clone());
    let spec = EmulatorSpec {
        host_audio: false,
        name: "QEMU".into(),
        provider: EmulatorBackend::OhosQemu,
        image: root.into(),
        arch: "arm64".into(),
        version: "test".into(),
        api_version: None,
        kind: "phone".into(),
        cpu: 2,
        memory_mb: 2048,
        storage_gb: 4,
        width: 640,
        height: 920,
    };
    let caps = session.probe(&spec).unwrap();
    assert!(caps.rotation && caps.location);
    assert_eq!(caps.folds, [Fold::Open, Fold::Closed]);
    for sensor in [
        Sensor::Light,
        Sensor::Shake,
        Sensor::Thermal,
        Sensor::Gyroscope,
        Sensor::Magnetic,
        Sensor::Proximity,
        Sensor::Barometer,
    ] {
        assert!(caps.sensors.contains(&sensor));
    }
    assert!(caps.camera && caps.latency);
    assert_eq!(session.display_size().unwrap(), Some((640, 920)));
    use EmulatorControl::*;
    session
        .execute(&spec, SetCameraPattern("moving".into()))
        .unwrap();
    assert!(
        session
            .execute(&spec, SetCameraPattern("bars;exit".into()))
            .is_err()
    );
    session
        .execute(&spec, SetSensorAxes(Sensor::Gyroscope, [0.25, -1.5, 0.]))
        .unwrap();
    session
        .execute(&spec, SetSensorAxes(Sensor::Magnetic, [0.25, -1.5, 0.]))
        .unwrap();
    assert!(
        session
            .execute(&spec, SetSensorAxes(Sensor::Gyroscope, [0., f64::NAN, 0.]))
            .is_err()
    );
    session
        .execute(&spec, SetSensor(Sensor::Barometer, 1013.25))
        .unwrap();
    session
        .execute(&spec, SetSensor(Sensor::Thermal, 37.5))
        .unwrap();
    session.execute(&spec, SetLatency(250)).unwrap();
    assert!(session.execute(&spec, SetLatency(120)).is_err());
    session.execute(&spec, Rotate { clockwise: false }).unwrap();
    assert_eq!(fs::read_to_string(root.join("angle")).unwrap().trim(), "3");
    session.execute(&spec, Rotate { clockwise: true }).unwrap();
    session.execute(&spec, SetFoldState(Fold::Closed)).unwrap();
    assert!(session.execute(&spec, SetFoldState(Fold::Open)).is_err());
    assert!(
        session
            .execute(&spec, SetFoldState(Fold::HalfOpen))
            .is_err()
    );
    session
        .execute(
            &spec,
            SetLocation {
                latitude: 1.,
                longitude: -2.,
                altitude: Some(8.),
            },
        )
        .unwrap();
    assert!(
        session
            .execute(&spec, SetSensor(Sensor::Light, f64::NAN))
            .is_err()
    );
    assert!(
        session
            .execute(&spec, SetSensor(Sensor::Light, 77.))
            .is_err()
    );
    session
        .execute(&spec, SetSensor(Sensor::Light, 100.))
        .unwrap();
    session
        .execute(&spec, SetSensor(Sensor::Shake, 1.))
        .unwrap();
    assert_eq!(
        fs::read_to_string(root.join("axes")).unwrap().trim(),
        "0.2,9.8,0"
    );
    fs::write(root.join("denied"), "").unwrap();
    let caps = session.probe(&spec).unwrap();
    assert!(!caps.rotation && !caps.location && caps.folds.is_empty() && caps.sensors.is_empty());
    let before = fs::read(root.join("commands")).unwrap();
    assert!(session.execute(&spec, Rotate { clockwise: true }).is_err());
    assert!(
        session
            .execute(&spec, SetSensor(Sensor::Light, 2.))
            .is_err()
    );
    closed.store(true, Ordering::Release);
    assert!(session.execute(&spec, SetNetwork(true)).is_err());
    assert_eq!(fs::read(root.join("commands")).unwrap(), before);
}
