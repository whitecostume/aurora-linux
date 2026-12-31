use super::*;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};
use zbus::blocking::connection::Builder;

#[test]
fn begin_authentication_waits_for_the_dialog_and_allows_cancellation() {
    struct Bus(Child);
    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let mut bus = Bus(Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the private test bus"));
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let build = || Builder::address(address.trim()).unwrap();
    let authority = build().name(SERVICE).unwrap().build().unwrap();
    let (requests, prompts) = mpsc::channel();
    let agent = build()
        .serve_at(
            AGENT_PATH,
            Agent {
                requests,
                pending: Mutex::new(HashMap::new()),
            },
        )
        .unwrap()
        .build()
        .unwrap();

    let destination = agent.unique_name().unwrap().as_str().to_owned();
    for (cookie, cancelled) in [("success", false), ("cancelled", true)] {
        let caller = authority.clone();
        let agent = destination.clone();
        let (reply, received) = mpsc::channel();
        let call = std::thread::spawn(move || {
            let uid = unsafe { libc::getuid() };
            let identities = vec![("unix-user", HashMap::from([("uid", OwnedValue::from(uid))]))];
            let result = caller.call_method(
                Some(agent.as_str()),
                AGENT_PATH,
                Some(aurora_polkit_agent::AGENT_INTERFACE),
                "BeginAuthentication",
                &(
                    UPDATE_ACTION,
                    "",
                    "",
                    HashMap::<&str, &str>::new(),
                    cookie,
                    identities,
                ),
            );
            let _ = reply.send(result);
        });
        let prompt = prompts
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|err| {
                panic!("dialog request failed: {err}, {:?}", received.try_recv())
            });
        assert!(matches!(
            received.recv_timeout(Duration::from_millis(150)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        if cancelled {
            authority
                .call_method(
                    Some(destination.as_str()),
                    AGENT_PATH,
                    Some(aurora_polkit_agent::AGENT_INTERFACE),
                    "CancelAuthentication",
                    &(cookie,),
                )
                .unwrap();
            assert!(prompt.cancelled.load(Ordering::Relaxed));
        }
        prompt
            .completed
            .unwrap()
            .try_send(if cancelled {
                Outcome::Cancelled
            } else {
                Outcome::Success
            })
            .unwrap();
        let result = received.recv_timeout(Duration::from_secs(5)).unwrap();
        if cancelled {
            assert!(matches!(
                result,
                Err(zbus::Error::MethodError(name, _, _))
                  if name.as_str() == "org.freedesktop.PolicyKit1.Error.Cancelled"
            ));
        } else {
            result.unwrap();
        }
        call.join().unwrap();
    }
}
