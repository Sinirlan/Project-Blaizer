//! #7 phase 6c: the tuning hash follows a changed physics tunable and ignores the AI's, the cameras' and the network
//! cars' own, and untouched it is `motor_net::proto::DEFAULT_TUNE` (#578). One test in its own process (the values
//! are `static`s of the program, see `live_tunables.rs`).

use motor_sim::fingerprint::{tune_hash, tune_lines};

#[test]
fn the_tuning_hash_follows_physics_tunables_only() {
    let base = tune_hash();
    assert!(tune_lines().is_empty(), "nothing has touched a tunable: {:?}", tune_lines());
    // #578: the weekly challenge counts a time as official only with this tuning, by the protocol's constant
    assert_eq!(base, motor_net::proto::DEFAULT_TUNE, "the default tuning hash is the protocol's DEFAULT_TUNE");

    // a network car's setting (not physics) and a camera's: no difference
    let predict = motor_tune::find("crates/motor-sim/src/netcar.rs", "NET_MAX_PREDICT").expect("registered");
    predict.set_value(predict.default_f64() + 0.25);
    assert!(predict.modified());
    assert_eq!(tune_hash(), base, "a network car's tunable is no physics");
    predict.reset();

    // the car's own physics: the hash changes with the value, back at the default it is the base again
    let downforce = motor_tune::find("crates/motor-sim/src/car.rs", "DOWNFORCE").expect("registered");
    downforce.set_value(downforce.default_f64() * 2.0);
    let a = tune_hash();
    assert_ne!(a, base);
    assert_eq!(tune_lines().len(), 1);
    assert!(tune_lines()[0].starts_with("motor_sim::car::DOWNFORCE "), "{:?}", tune_lines());
    downforce.set_value(downforce.default_f64() * 3.0);
    assert_ne!(tune_hash(), a, "another value, another hash");
    downforce.reset();
    assert_eq!(tune_hash(), base);
}
