//! Turns through the person's server, the real binary in a fresh home against a scripted model
//! (`specs/one-server.md`, "The CLI as a client"): from a terminal, the server starts and
//! outlives it, a new folder is asked about once, an approval and a project's trust are
//! answered in place, `-c` continues the folder's thread, Ctrl-C stops the turn, and a client
//! killed mid-turn leaves the turn to finish; the home folder's turns are chats; and `glave`
//! alone opens the folder's project, its newest thread with `-c`, or the person's Chats, in the
//! home folder or when they would not make the folder a project.
//! With no one at the terminal and no server running, the turn runs in the command's own
//! process, answered by no one, and leaves no server behind.

use std::time::Instant;

use glave_event::{Body, RawEvent, ThreadId, decode};
use glave_ports::testing::HUNG;
use glave_provider_openai::fake::{FakeServer, Reply};
use glave_session::client::Remote;
use glave_session::protocol::{Answer, Reply as Answered, Request, Status};
use serde_json::json;

use crate::support::*;

/// `place` where the person's settings answer with the model `m`, ask before changes (Ask first),
/// and title no threads (a title call would take one of the model's replies).
pub(crate) fn asking(name: &str) -> Place {
    let place = place(name);
    choose(&place, "model", "\"m\"");
    choose(&place, "permissions", "\"ask\"");
    choose(&place, "titles", "false");
    place
}

/// A model that writes `ran.txt` once, a change that asks in Ask first, then says `then`, then
/// each of `after`.
pub(crate) fn touching(then: &str, after: &[&str]) -> FakeServer {
    let touch = json!({"path": "ran.txt", "content": "ran\n"});
    let replies = [
        Reply::tool_call("call_1", "write", &touch),
        Reply::text(then),
    ];
    let more = after.iter().map(|text| Reply::text(text));
    FakeServer::start(replies.into_iter().chain(more).collect()).unwrap()
}

/// `shown`, with what the person's server in `place` wrote to its log, for a failure to say why.
pub(crate) fn with_log(place: &Place, shown: &str) -> String {
    let log = std::fs::read_to_string(place.home.join("run/server.log")).unwrap_or_default();
    format!("{shown}\n--- the server's log ---\n{log}")
}

/// The person's server in `place`, as a program on this computer reaches it.
pub(crate) fn api(place: &Place) -> Remote {
    let url = std::fs::read_to_string(place.home.join("serve.url")).unwrap();
    let token = std::fs::read_to_string(place.home.join("serve.token")).unwrap();
    Remote::new(url.trim(), token.trim().to_owned()).unwrap()
}

/// The newest thread of the project `place`'s folder leads to.
pub(crate) async fn newest_thread(remote: &Remote, place: &Place) -> ThreadId {
    let path = std::fs::canonicalize(&place.project).unwrap();
    let found = Request::ProjectFind {
        path: path.to_string_lossy().into_owned(),
    };
    let Answered::Projects { projects, .. } = remote.request(&found).await.unwrap() else {
        panic!("projects")
    };
    let listed = Request::ThreadList {
        project: Some(projects[0].id),
        limit: Some(1),
        show: None,
        cursor: None,
    };
    let Answered::Threads { threads, .. } = remote.request(&listed).await.unwrap() else {
        panic!("threads")
    };
    threads[0].id
}

/// `thread`'s status now.
pub(crate) async fn status(remote: &Remote, thread: ThreadId) -> Status {
    let Answered::Thread { thread: summary } = remote
        .request(&Request::ThreadGet { thread })
        .await
        .unwrap()
    else {
        panic!("a thread")
    };
    summary.status
}

/// What `thread` recorded, in order.
pub(crate) async fn events(remote: &Remote, thread: ThreadId) -> Vec<RawEvent> {
    let page = Request::ThreadEvents {
        thread,
        after: None,
        limit: None,
    };
    let answered = remote.request(&page).await.unwrap();
    let Answered::Events { events, .. } = answered else {
        panic!("events, not {answered:?}")
    };
    events
}

/// The kinds of what `thread` recorded, in order.
pub(crate) async fn recorded(remote: &Remote, thread: ThreadId) -> Vec<String> {
    let events = events(remote, thread).await;
    events
        .iter()
        .map(|raw| raw.kind.as_str().to_owned())
        .collect()
}

/// Returns once `thread` is `wanted`, read again until it is; if it is hung first, fails with
/// what it was last, what it recorded, and the server's log.
pub(crate) async fn once(place: &Place, remote: &Remote, thread: ThreadId, wanted: Status) {
    let deadline = Instant::now() + HUNG;
    let mut last = None;
    while Instant::now() < deadline {
        let now = status(remote, thread).await;
        if now == wanted {
            return;
        }
        last = Some(now);
    }
    let kinds = recorded(remote, thread).await;
    let never = format!(
        "{thread} never became {wanted:?} in {HUNG:?}: it was {last:?} last, having recorded \
         {kinds:?}"
    );
    panic!("{}", with_log(place, &never));
}

/// Allows the change `thread`'s turn waits at, as another client would, and sees the turn
/// finish and the change made.
pub(crate) async fn allowed_elsewhere(
    place: &Place,
    model: &FakeServer,
    remote: &Remote,
    thread: ThreadId,
) {
    let approval = events(remote, thread)
        .await
        .into_iter()
        .find_map(|raw| match decode(raw).unwrap().body {
            Body::ApprovalRequested(asked) => Some(asked.call_id),
            _ => None,
        })
        .unwrap();
    let decide = Request::ApprovalDecide {
        thread,
        approval,
        decision: Answer::AllowOnce,
    };
    remote.request(&decide).await.unwrap();
    assert!(model.wait_for_requests(2, HUNG), "the turn went on");
    once(place, remote, thread, Status::Idle).await;
    assert!(place.project.join("ran.txt").exists());
}

#[test]
fn a_turn_goes_through_the_person_s_server_which_asks_once_for_a_new_folder() {
    // A short name: the socket's path must stay short enough for a socket.
    let place = asking("tn");
    let _stopped = Stopped(&place);
    let model = touching("Done.", &["Again."]);
    let mut declined = terminal(&place, &model, &["touch it"]);
    typed(&mut declined, "n\n");
    let said = declined.wait_with_output().unwrap();
    let shown = with_log(&place, &text(&said));
    assert!(said.status.success(), "{shown}");
    assert!(shown.contains("a glave project? [y/N]"), "{shown}");
    assert!(shown.contains("nothing was made"), "{shown}");
    assert!(model.received().is_empty(), "nothing ran: {shown}");

    let mut made = terminal(&place, &model, &["touch it"]);
    typed(&mut made, "y\ny\n");
    let said = made.wait_with_output().unwrap();
    let shown = text(&said);
    assert!(said.status.success(), "{shown}");
    assert!(
        shown.contains("a glave project? [y/N]"),
        "asked again: {shown}"
    );
    assert!(shown.contains("Done."), "{shown}");
    assert!(place.project.join("ran.txt").exists(), "allowed: {shown}");

    let continued = terminal(&place, &model, &["-c", "and again"]);
    let said = continued.wait_with_output().unwrap();
    let shown = text(&said);
    assert!(said.status.success(), "{shown}");
    assert!(!shown.contains("a glave project?"), "asked once: {shown}");
    assert!(shown.contains("Again."), "{shown}");
    let last = model.received().last().unwrap().body.clone();
    let asked = said_by(&last, "user");
    assert!(
        asked.iter().any(|said| said.contains("touch it")),
        "{asked:?}"
    );
    // Every terminal is gone; the server they started is not.
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_glave"))
        .args(["server", "status"])
        .envs(NO_MAKERS)
        .env("GLAVE_HOME", &place.home)
        .output()
        .unwrap();
    assert_eq!(status.status.code(), Some(0), "{}", text(&status));
}

/// What `role` said in a request the model received.
fn said_by(body: &serde_json::Value, role: &str) -> Vec<String> {
    said(body, role)
}

#[test]
fn ctrl_c_stops_the_turn_and_the_server_goes_on() {
    let place = asking("tc");
    let _stopped = Stopped(&place);
    let model = FakeServer::start(vec![Reply::Stall]).unwrap();
    let mut turn = terminal(&place, &model, &["wait for it"]);
    typed(&mut turn, "y\n");
    assert!(model.wait_for_requests(1, HUNG), "the model was asked");
    typed(&mut turn, "\x03");
    let said = turn.wait_with_output().unwrap();
    assert_eq!(said.status.code(), Some(130), "{}", text(&said));
    glave_ports::block_on!(async {
        let remote = api(&place);
        let thread = newest_thread(&remote, &place).await;
        once(&place, &remote, thread, Status::Idle).await;
    });
}

#[test]
fn a_client_killed_mid_turn_leaves_the_turn_to_finish_answered_by_any_client() {
    let place = asking("tk");
    let _stopped = Stopped(&place);
    let model = touching("Finished.", &[]);
    let mut turn = terminal(&place, &model, &["touch it"]);
    typed(&mut turn, "y\n");
    assert!(model.wait_for_requests(1, HUNG), "the model was asked");
    turn.kill().unwrap();
    turn.wait().unwrap();
    glave_ports::block_on!(async {
        let remote = api(&place);
        let thread = newest_thread(&remote, &place).await;
        once(&place, &remote, thread, Status::Waiting).await;
        allowed_elsewhere(&place, &model, &remote, thread).await;
    });
}

#[test]
fn a_project_s_trust_is_asked_in_the_terminal_once() {
    let place = asking("tt");
    let _stopped = Stopped(&place);
    crate::project::bring_server(&place);
    let model = FakeServer::start(vec![Reply::text("Hi."), Reply::text("Hi again.")]).unwrap();
    let mut first = terminal(&place, &model, &["hello"]);
    typed(&mut first, "y\ny\n");
    let said = first.wait_with_output().unwrap();
    let shown = with_log(&place, &text(&said));
    assert!(said.status.success(), "{shown}");
    assert!(
        shown.contains("This project can run commands on your computer"),
        "{shown}"
    );
    assert!(shown.contains("Trust them?"), "{shown}");
    assert!(shown.contains("Hi."), "{shown}");
    let second = terminal(&place, &model, &["hello again"]);
    let said = second.wait_with_output().unwrap();
    let shown = text(&said);
    assert!(said.status.success(), "{shown}");
    assert!(!shown.contains("Trust them?"), "trusted once: {shown}");
    assert!(shown.contains("Hi again."), "{shown}");
}

#[test]
fn a_turn_in_the_home_folder_is_a_chat_and_asks_about_no_project() {
    let place = asking("th");
    let model = FakeServer::start(vec![Reply::text("Hello.")]).unwrap();
    // The person's server runs with the person's own environment; only this terminal's
    // home folder is the folder it runs in.
    let (_served, _) = crate::http::serve_http(&place, &model, &[]);
    let home = place.project.to_string_lossy().into_owned();
    let chat = terminal_with(&place, &model, &["hi"], &[("HOME", &home)]);
    let said = chat.wait_with_output().unwrap();
    let shown = with_log(&place, &text(&said));
    assert!(said.status.success(), "{shown}");
    assert!(!shown.contains("a glave project?"), "{shown}");
    assert!(shown.contains("Hello."), "{shown}");
    glave_ports::block_on!(async {
        let listed = api(&place)
            .request(&Request::ProjectList { limit: None })
            .await
            .unwrap();
        let Answered::Projects { projects, .. } = listed else {
            panic!("projects")
        };
        let kinds: Vec<_> = projects.iter().map(|project| project.kind).collect();
        assert_eq!(kinds, [glave_ports::ProjectKind::Personal], "only Chats");
    });
}

#[test]
fn with_no_one_at_the_terminal_a_turn_runs_here_declines_what_asks_and_leaves_no_server() {
    let place = asking("tx");
    let model = touching("I could not.", &[]);
    let said = glave(&place, &model, &["touch it"], "");
    let shown = text(&said);
    assert!(said.status.success(), "{shown}");
    assert!(
        shown.contains("not run: no one here to approve it"),
        "{shown}"
    );
    assert!(!place.project.join("ran.txt").exists(), "{shown}");
    assert!(
        !place.home.join("run/server.sock").exists(),
        "no server started"
    );
    assert!(
        !place.home.join("run/server.log").exists(),
        "no server started"
    );
}

/// Every file a turn made prints as one line, in the server's words, after its receipt.
#[test]
fn a_file_the_turn_made_prints_as_one_line() {
    let place = place("tm");
    choose(&place, "model", "\"m\"");
    choose(&place, "permissions", "\"full-access\"");
    choose(&place, "titles", "false");
    let budget = json!({"path": "budget.csv", "content": "Item,Total\nFlights,780\n"});
    let model = FakeServer::start(vec![
        Reply::tool_call("call_1", "write", &budget),
        Reply::text("Made a budget."),
    ])
    .unwrap();
    let said = glave(&place, &model, &["make a budget"], "");
    let shown = text(&said);
    assert!(said.status.success(), "{shown}");
    assert!(
        shown.contains("Made a spreadsheet: budget · Kept with this chat"),
        "{shown}"
    );
}

/// A file glave can't read without more memory than reading should take (a spreadsheet calamine
/// holds at some 3 GB, `reading.rs`) ends the reader that reads it, never the server: the turn
/// ends, the file is kept and only downloads, and a file beside it reads as it should.
#[test]
fn a_file_that_would_take_too_much_to_read_ends_its_reader_never_the_server() {
    let place = place("tr");
    choose(&place, "model", "\"m\"");
    choose(&place, "permissions", "\"full-access\"");
    choose(&place, "titles", "false");
    let files = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files");
    std::fs::copy(
        format!("{files}/budget.xlsx"),
        place.project.join(".budget.xlsx"),
    )
    .unwrap();
    std::fs::write(
        place.project.join(".spread.xlsx"),
        crate::reading::spread_workbook(),
    )
    .unwrap();
    let copy = json!({"command": "cp .spread.xlsx huge.xlsx && cp .budget.xlsx budget.xlsx"});
    let model = FakeServer::start(vec![
        Reply::tool_call("call_1", "bash", &copy),
        Reply::text("Made them."),
    ])
    .unwrap();
    let said = glave(&place, &model, &["make the workbooks"], "");
    let shown = text(&said);
    assert!(said.status.success(), "{shown}");
    assert!(
        shown.contains("Made a spreadsheet: budget (1 sheet) · Kept with this chat"),
        "{shown}"
    );
    assert!(
        shown.contains(
            "Made a spreadsheet: huge · Kept with this chat · glave couldn't read this file to \
             show it: download it to open it"
        ),
        "{shown}"
    );
}

#[test]
fn glave_alone_opens_the_folder_s_project_asking_once_else_the_person_s_chats() {
    let place = asking("ta");
    let _stopped = Stopped(&place);
    let model = FakeServer::start(vec![Reply::text("Hi.")]).unwrap();
    let projects = || {
        glave_ports::block_on!(async {
            let path = std::fs::canonicalize(&place.project).unwrap();
            let found = Request::ProjectFind {
                path: path.to_string_lossy().into_owned(),
            };
            let Answered::Projects { projects, .. } = api(&place).request(&found).await.unwrap()
            else {
                panic!("projects")
            };
            projects
                .into_iter()
                .map(|project| project.id)
                .collect::<Vec<_>>()
        })
    };
    // Declined, the folder stays as it is and glave opens at the person's Chats. No screen
    // here, so the link is printed rather than opened.
    let mut declined = terminal(&place, &model, &[]);
    typed(&mut declined, "n\n");
    let said = declined.wait_with_output().unwrap();
    let shown = text(&said);
    assert!(said.status.success(), "{shown}");
    assert!(shown.contains("a glave project? [y/N]"), "{shown}");
    assert!(
        shown.contains("glave: opening your Chats; this folder stays as it is"),
        "{shown}"
    );
    assert!(shown.contains("/#code="), "the Chats open: {shown}");
    assert!(!shown.contains("/p/"), "{shown}");
    assert!(projects().is_empty(), "nothing was made: {shown}");
    let mut made = terminal(&place, &model, &[]);
    typed(&mut made, "y\n");
    let shown = text(&made.wait_with_output().unwrap());
    assert!(
        shown.contains("a glave project? [y/N]"),
        "asked again: {shown}"
    );
    let project = projects()[0];
    assert!(shown.contains(&format!("/p/{project}#code=")), "{shown}");
    // With --continue, at the newest thread there.
    let turn = terminal(&place, &model, &["hello"]);
    assert!(turn.wait_with_output().unwrap().status.success());
    let continued = terminal(&place, &model, &["-c"]);
    let shown = text(&continued.wait_with_output().unwrap());
    let thread = glave_ports::block_on!(newest_thread(&api(&place), &place));
    assert!(shown.contains(&format!("/t/{thread}#code=")), "{shown}");
    // The home folder is never a project: its page is the person's Chats.
    let home = place.project.to_string_lossy().into_owned();
    let chats = terminal_with(&place, &model, &[], &[("HOME", &home)]);
    let shown = text(&chats.wait_with_output().unwrap());
    assert!(!shown.contains("a glave project?"), "{shown}");
    assert!(shown.contains("/#code="), "{shown}");
    assert!(!shown.contains("/p/"), "{shown}");
}

#[test]
fn a_model_glave_does_not_run_is_refused_naming_those_it_does() {
    let place = asking("tm");
    let model = FakeServer::start(Vec::new()).unwrap();
    let (_served, _) = crate::http::serve_http(&place, &model, &[]);
    let said = glave(&place, &model, &["--model", "nobody's", "hi"], "");
    let shown = text(&said);
    assert!(!said.status.success(), "{shown}");
    assert!(shown.contains("it runs m"), "{shown}");
    assert!(model.received().is_empty(), "{shown}");
}
