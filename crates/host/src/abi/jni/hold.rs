use jni::{
    Env, EnvUnowned, jni_sig, jni_str,
    objects::{JClass, JLongArray, JObject, JObjectArray},
    refs::Global,
    sys::{jboolean, jint, jlong},
};

use super::{BridgeError, bridge, host_error, java_handle, store};
use crate::hold::{Holds, Release};

static HOLDS: Holds<Global<JObject<'static>>> = Holds::new();

/// docs/spec/queries/watches.yaml, Urls
fn released(env: &mut Env<'_>, hands: &[(Global<JObject<'static>>, Release)]) {
    let handed = hands
        .iter()
        .filter(|(_, release)| matches!(release, Release::Handed));
    let shown = hands
        .iter()
        .filter(|(_, release)| !matches!(release, Release::Dropped));
    let calls = handed
        .map(|(hand, _)| (hand, jni_str!("hand")))
        .chain(shown.map(|(hand, _)| (hand, jni_str!("shown"))));
    for (hand, name) in calls {
        if env.call_method(hand, name, jni_sig!("()V"), &[]).is_err() {
            return;
        }
    }
}

/// docs/spec/queries/watches.yaml, Taken
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_holdOpen<'local>(
    _env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jlong {
    java_handle(HOLDS.open())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_holdClose<'local>(
    _env: EnvUnowned<'local>,
    _class: JClass<'local>,
    hold: jlong,
) {
    drop(HOLDS.close(store(hold)));
}

fn landing<'local>(
    env: &mut EnvUnowned<'local>,
    context: &str,
    landed: &JLongArray<'local>,
    read: impl Fn() -> Option<i64>,
) -> jboolean {
    bridge(env, context, &mut |env| {
        let Some(at) = read() else {
            return Ok(false);
        };
        landed
            .set_region(env, 0, &[at])
            .map_err(|error| host_error(format!("no landing slot: {error}")).marker())?;
        Ok(true)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_holdMake<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    hold: jlong,
    landed: JLongArray<'local>,
) -> jboolean {
    landing(&mut env, "hold make", &landed, || HOLDS.make(store(hold)))
}

/// docs/spec/runtime/kernel.yaml, Acked
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_holdApplied<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    hold: jlong,
    landed: JLongArray<'local>,
) -> jboolean {
    landing(&mut env, "hold applied", &landed, || {
        HOLDS.applied(store(hold))
    })
}

/// docs/spec/mutations/optimistic.yaml, Plain
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_holdHeld<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    hold: jlong,
    releases: JLongArray<'local>,
) -> jboolean {
    bridge(&mut env, "hold held", &mut |env| {
        let (counted, holding) = HOLDS.held(store(hold));
        releases
            .set_region(env, 0, &[counted.cast_signed()])
            .map_err(|error| host_error(format!("no release slot: {error}")).marker())?;
        Ok(holding)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_holdUnmake<'local>(
    _env: EnvUnowned<'local>,
    _class: JClass<'local>,
    hold: jlong,
) -> jboolean {
    HOLDS.unmake(store(hold))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_holdLand<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    hold: jlong,
    stood: jboolean,
    landed: jlong,
    took: jint,
    subscribers: JLongArray<'local>,
    hands: JObjectArray<'local>,
) {
    bridge(&mut env, "hold land", &mut |env| {
        let took = u32::try_from(took)
            .map_err(|_| BridgeError::Protocol(format!("{took} is no count")).marker())?;
        let read = |env: &mut Env<'local>| -> jni::errors::Result<_> {
            let count = hands.len(env)?;
            let mut ids = vec![0; count];
            subscribers.get_region(env, 0, &mut ids)?;
            let mut taken = Vec::with_capacity(count);
            for (index, subscriber) in ids.into_iter().enumerate() {
                let hand = hands.get_element(env, index)?;
                taken.push((store(subscriber), env.new_global_ref(&hand)?));
                env.delete_local_ref(hand);
            }
            Ok(taken)
        };
        let given =
            read(env).map_err(|error| host_error(format!("no answers: {error}")).marker())?;
        released(
            env,
            &HOLDS.land(store(hold), stood.then_some(landed), took, given),
        );
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_holdRelease<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    hold: jlong,
) {
    bridge(&mut env, "hold release", &mut |env| {
        released(env, &HOLDS.release(store(hold)));
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_holdClear<'local>(
    _env: EnvUnowned<'local>,
    _class: JClass<'local>,
    hold: jlong,
) {
    drop(HOLDS.clear(store(hold)));
}
