//! The program's event listeners, and the events a dispatch reaches them by
//! (#407).
//!
//! A call that fires events before it returns (`ref.current.click()`,
//! `dispatchEvent(ev)`, [`fired_events`]) runs every listener its event may
//! reach, in the dispatching body's phase. **Wherever a dispatch may run,
//! every listener the dispatched event may reach runs there**: a dispatch in
//! a render makes those listeners' writes writes of that render, one in an
//! effect writes of that effect, one in a handler leaves them event-time. The
//! writer walk claims them there ([`crate::engine::setters`], the dispatch
//! block): it runs, at the dispatching call, every entry of the program's
//! [`Listeners`] whose events meet the call's.
//!
//! "May reach" is a superset. A call fires each of its events at a target of
//! some [`Kind`] (an element, the document, the window or an object reached
//! from it, another target: its [`Effect`]), and a listener is registered on
//! targets of some kinds: an event reaches a listener when the target's
//! path — the objects DOM's dispatch builds from the target by "get the
//! parent" — passes through the listener's kind ([`Effect::reaches`], #428).
//! Within the element kind no node is read but a host ref's
//! ([`Fired::narrowed`]): a dispatch at an element reaches every element
//! listener of its event in any component. An event is a name, compared
//! without case: a listener hears the events it is registered for, and a
//! dispatch fires the events [`fired_events`] lists, any event when the name
//! is not a literal.
//!
//! An entry is one position whose value a DOM listener runs: a host
//! element's `on*` prop, whatever its value (a literal, a setter, a prop, a
//! call result), an argument of `addEventListener`, an argument (or an
//! options member) a package hook's timing table times
//! [`Listener`](crate::engine::timing::ArgTiming::Listener). The writer walk
//! records each where it reads it, the same place it marks the rows below
//! it a listener's ([`crate::engine::setters::SlotWriter::listener`]), so
//! every marked position of those kinds is an entry, and what the relation
//! says the value there holds is what the dispatch runs
//! ([`crate::engine::setters::dispatch_claims`]). A component element's prop
//! is no entry: the child's own bodies run
//! it, a listener position of the child's own included, which is an entry.
//! Neither is a host `ref` callback, which React runs at commit, as its
//! element's commit effect (#412), and no dispatch runs. A value handed to
//! code the analysis does not see is no
//! entry either: that code may attach it to anything, and its row stays the
//! hand-over it is.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::engine::setters::{Dispatched, ListenerRun, WalkClass};
use crate::ir::{expr::Expr, types::ExprId};

/// The string a name holds where it is read, when the analysis knows it (a
/// module-level `const` of a string literal no local binding shadows,
/// #407): an event name written through a constant.
pub(crate) type Consts<'c> = &'c dyn Fn(&str) -> Option<String>;

/// No name holds a known string.
pub(crate) fn no_consts(_: &str) -> Option<String> {
    None
}

/// A set of event names, lowercased, or every event.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Events {
    /// Every event: a name the analysis does not know.
    Any,
    /// These names, sorted.
    Of(Vec<String>),
}

impl Events {
    fn of(names: &[&str]) -> Events {
        let mut names: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
        names.sort();
        names.dedup();
        Events::Of(names)
    }

    /// Do the two sets share an event?
    pub(crate) fn meets(&self, other: &Events) -> bool {
        match (self, other) {
            (Events::Of(a), Events::Of(b)) => a.iter().any(|n| b.contains(n)),
            _ => true,
        }
    }

    /// The events a listener registered for the event `name` hears: that
    /// event, any when `name` is not a string literal or a name `consts`
    /// knows the string of. A `change` listener hears the `change` a control
    /// fires when it loses the focus after an edit ([`BLUR_CHANGE`]).
    pub(crate) fn named(name: Option<&Expr>, consts: Consts<'_>) -> Events {
        match name.map(Expr::peel_ts) {
            Some(Expr::Lit(crate::ir::expr::Prim::String(n))) => Events::listening_to(n),
            Some(Expr::Var(v)) => consts(v).map_or(Events::Any, |n| Events::listening_to(&n)),
            _ => Events::Any,
        }
    }

    /// What a listener registered for one of the events `names` hears: the
    /// value of its name argument, one of a known set of strings (#419).
    pub(crate) fn of_values(names: &std::collections::BTreeSet<String>) -> Events {
        names
            .iter()
            .map(|n| Events::listening_to(n))
            .reduce(|a, b| a.join(&b))
            .unwrap_or(Events::Of(Vec::new()))
    }

    /// What a listener registered for the event `name` hears, any event
    /// when the name is not known ([`Self::named`]).
    pub(crate) fn of_name(name: Option<&str>) -> Events {
        name.map_or(Events::Any, Events::listening_to)
    }

    /// Every event either set holds.
    pub(crate) fn join(&self, other: &Events) -> Events {
        match (self, other) {
            (Events::Of(a), Events::Of(b)) => {
                let mut names: Vec<String> = a.iter().chain(b).cloned().collect();
                names.sort();
                names.dedup();
                Events::Of(names)
            }
            _ => Events::Any,
        }
    }

    /// What a native listener of the event `name` hears.
    fn listening_to(name: &str) -> Events {
        match name.eq_ignore_ascii_case("change") {
            true => Events::of(&["change", BLUR_CHANGE]),
            false => Events::of(&[name]),
        }
    }

    /// The native events React DOM calls a host element's `prop` for: the
    /// dependencies it registers the prop with (react-dom 19.3.1,
    /// `cjs/react-dom-client.development.js`: `registerSimpleEvent` for each
    /// of `simpleEventPluginEvents`, lines 28109-28113 and 30084-30099, and
    /// `registerDirectEvent` / `registerTwoPhaseEvent` for the plugin events,
    /// lines 30100-30139; `registerTwoPhaseEvent` registers the `Capture`
    /// form with the same dependencies, line 1584). A prop React does not
    /// register hears every event.
    pub(crate) fn of_prop(prop: &str) -> Events {
        let prop = if crate::ir::expr::is_form_action_prop(prop) {
            "onSubmit"
        } else {
            prop
        };
        let Some(name) = prop.strip_prefix("on") else {
            return Events::Any;
        };
        let name = name.strip_suffix("Capture").unwrap_or(name);
        let deps: &[&str] = match name {
            "MouseEnter" | "MouseLeave" => &["mouseout", "mouseover"],
            "PointerEnter" | "PointerLeave" => &["pointerout", "pointerover"],
            // Registered for `change click focusin focusout input keydown
            // keyup selectionchange` (line 30105), but `ChangeEventPlugin`
            // (`extractEvents$1`, lines 21262-21298) queues `onChange` only
            // for a `change` on a `select` or file input
            // (`getTargetInstForChangeEvent`, line 3723) or a custom
            // element, an `input` or `change` on a text input or `textarea`
            // (`getTargetInstForInputOrChangeEvent`, line 3769) when
            // `isInputEventSupported`, and a `click` on a checkbox or radio
            // (`getTargetInstForClickEvent`, line 3766). `focusin`,
            // `focusout`, `keydown`, `keyup` and `selectionchange` serve the
            // polyfill branch alone, taken when `isInputEventSupported` is
            // false (lines 3746-3765; set at 28069-28073: the `input` event
            // exists and the engine is not IE 9 or older), which no engine
            // React 19 supports takes (`docs/limitations.md`). React 19.3.1
            // runs nothing on a controlled input's `focusout` here.
            "Change" => &["change", "click", "input"],
            "Select" => &[
                "focusout",
                "contextmenu",
                "dragend",
                "focusin",
                "keydown",
                "keyup",
                "mousedown",
                "mouseup",
                "selectionchange",
            ],
            "BeforeInput" => &["compositionend", "keypress", "textInput", "paste"],
            "CompositionEnd" => &[
                "compositionend",
                "focusout",
                "keydown",
                "keypress",
                "keyup",
                "mousedown",
            ],
            "CompositionStart" => &[
                "compositionstart",
                "focusout",
                "keydown",
                "keypress",
                "keyup",
                "mousedown",
            ],
            "CompositionUpdate" => &[
                "compositionupdate",
                "focusout",
                "keydown",
                "keypress",
                "keyup",
                "mousedown",
            ],
            "DoubleClick" => &["dblclick"],
            "Focus" => &["focusin"],
            "Blur" => &["focusout"],
            // `getVendorPrefixedEventName`: the bare name, or a prefixed
            // one in an engine that has only that.
            "AnimationEnd" => &["animationend", "webkitAnimationEnd"],
            "AnimationIteration" => &["animationiteration", "webkitAnimationIteration"],
            "AnimationStart" => &["animationstart", "webkitAnimationStart"],
            "TransitionRun" => &["transitionrun", "webkitTransitionRun"],
            "TransitionStart" => &["transitionstart", "webkitTransitionStart"],
            "TransitionCancel" => &["transitioncancel", "webkitTransitionCancel"],
            "TransitionEnd" => &["transitionend", "webkitTransitionEnd"],
            simple => {
                let mut chars = simple.chars();
                let camel: String = chars
                    .next()
                    .map(|c| c.to_ascii_lowercase())
                    .into_iter()
                    .chain(chars)
                    .collect();
                if !SIMPLE_EVENTS.contains(&camel.as_str()) {
                    return Events::Any;
                }
                return Events::of(&[camel.as_str()]);
            }
        };
        Events::of(deps)
    }
}

/// The kind of the target an event is fired at, which decides the objects
/// the event travels through (DOM Standard, "dispatch": the event path is
/// built from the target by "get the parent").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Kind {
    /// A node of the tree: its path is its ancestors, the document and the
    /// window (a node's "get the parent" is its assigned slot or parent; a
    /// document's, its relevant global object).
    Element,
    /// The document: its path is the document and the window.
    Document,
    /// The window, or an object reached from it that is no node (the
    /// `navigation`, its history entries, `history`, `visualViewport`): a
    /// `Window`'s "get the parent" returns null, as an `EventTarget`'s does.
    Window,
    /// Any other target (an `AbortSignal`, an `XMLHttpRequest`, a
    /// `FileReader`, a `CloseWatcher`, a program's `EventTarget`): no node,
    /// no parent, its path is itself.
    Other,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Element, Kind::Document, Kind::Window, Kind::Other];

    fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// A set of target kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct Kinds(u8);

impl Kinds {
    pub(crate) const ELEMENT: Kinds = Kinds(1);
    pub(crate) const DOCUMENT: Kinds = Kinds(2);
    pub(crate) const WINDOW: Kinds = Kinds(4);
    pub(crate) const OTHER: Kinds = Kinds(8);
    /// No kind: a receiver that is no event target.
    pub(crate) const NONE: Kinds = Kinds(0);
    /// Every kind: a target the analysis does not know.
    pub(crate) const ALL: Kinds = Kinds(15);

    pub(crate) fn has(self, k: Kind) -> bool {
        self.0 & k.bit() != 0
    }

    pub(crate) fn union(self, other: Kinds) -> Kinds {
        Kinds(self.0 | other.0)
    }

    /// The kinds of the objects an event fired at a target of kind `k`
    /// passes through, the target included: a listener registered on one of
    /// them may hear it (capture or bubble), one on any other never does.
    fn path(k: Kind) -> Kinds {
        match k {
            Kind::Element => Kinds(Kinds::ELEMENT.0 | Kinds::DOCUMENT.0 | Kinds::WINDOW.0),
            Kind::Document => Kinds(Kinds::DOCUMENT.0 | Kinds::WINDOW.0),
            Kind::Window => Kinds::WINDOW,
            Kind::Other => Kinds::OTHER,
        }
    }
}

/// What a call fires before it returns: for each kind of target, the events
/// fired at a target of that kind (the dispatch effect of the call, #428).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub(crate) struct Effect([Option<Events>; 4]);

impl Effect {
    /// `events` fired at a target of one of the kinds `at`.
    pub(crate) fn at(at: Kinds, events: Events) -> Effect {
        let mut out = Effect::default();
        for k in Kind::ALL {
            if at.has(k) {
                out.0[k as usize] = Some(events.clone());
            }
        }
        out
    }

    /// Any event at any target: a call the analysis cannot read.
    pub(crate) fn any() -> Effect {
        Effect::at(Kinds::ALL, Events::Any)
    }

    /// Everything either effect fires.
    pub(crate) fn join(&self, other: &Effect) -> Effect {
        let mut out = self.clone();
        for k in Kind::ALL {
            let i = k as usize;
            out.0[i] = match (&self.0[i], &other.0[i]) {
                (Some(a), Some(b)) => Some(a.join(b)),
                (a, b) => a.clone().or_else(|| b.clone()),
            };
        }
        out
    }

    /// The events fired at targets of kind `k`.
    fn events_at(&self, k: Kind) -> Option<&Events> {
        self.0[k as usize].as_ref()
    }

    /// May an event of this effect reach a listener with the ear `ear`: an
    /// event fired at a target of kind `k` whose path passes through a kind
    /// `j` where the listener hears that event.
    pub(crate) fn reaches(&self, ear: &Ear) -> bool {
        Kind::ALL.into_iter().any(|k| {
            self.events_at(k).is_some_and(|fired| {
                Kind::ALL.into_iter().any(|j| {
                    Kinds::path(k).has(j) && ear.0.events_at(j).is_some_and(|h| fired.meets(h))
                })
            })
        })
    }
}

/// What a listener hears, by the kind of target it is registered on (#428).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Ear(Effect);

impl Ear {
    /// A listener of `hears` registered on a target of one of the kinds `on`.
    pub(crate) fn on(on: Kinds, hears: Events) -> Ear {
        Ear(Effect::at(on, hears))
    }

    /// A host element's `on*` prop hearing `hears`: React DOM listens at
    /// the root container, an element (`listenToAllSupportedEvents`,
    /// react-dom 19.3.1), so the prop hears its events only from an element;
    /// `selectionchange`, for `onSelect`, React listens to on the root's
    /// document ("listenToNativeEvent('selectionchange', false,
    /// ownerDocument)"), and that event only.
    pub(crate) fn host(hears: Events) -> Ear {
        let selection = Events::of(&["selectionchange"]);
        let mut ear = Ear::on(Kinds::ELEMENT, hears.clone());
        if hears.meets(&selection) {
            ear.0.0[Kind::Document as usize] = Some(selection);
        }
        ear
    }
}

/// What the program's dispatches may fire, joined over every dispatching
/// call of every body of the program (#219, #422, #428): `None` when no body
/// dispatches.
///
/// A registered listener (an `addEventListener` argument, a host element's
/// `on*` prop, a package hook's argument timed `Listener`: every position of
/// [`Listeners`]) runs where it is registered, ⊤, only when
/// [`Self::reach`] says some dispatch may fire an event it hears; any other
/// listener is the event handler it is. The program's dispatches are the only
/// synchronous sources of an event the analysis does not otherwise model: a
/// user's or the browser's event runs a listener from no React phase, and
/// what code the analysis does not see dispatches is a limit written down
/// (`docs/limitations.md`). A dispatch fires what [`fired_events`] lists for
/// it — a `click()` or a `requestSubmit()` what the HTML Standard lets them
/// fire before they return (#427), any event when it cannot say (a
/// dispatched value) — and a listener hears what it is registered for, any
/// event when its name is not a literal or a known constant, at the kinds of
/// target it fires at ([`Effect`]): a listener is reached by a dispatch of
/// its event at a target whose path passes through the kinds it is
/// registered on ([`Self::reach_on`]), and a listener no dispatch can reach
/// runs only on a user's or the browser's event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dispatches(Option<Effect>);

/// No body of the program dispatches.
pub(crate) static NO_DISPATCH: Dispatches = Dispatches(None);

impl Dispatches {
    /// What a dispatching call firing `fired` adds.
    pub(crate) fn add(&mut self, fired: &Effect) {
        self.0 = Some(match &self.0 {
            Some(e) => e.join(fired),
            None => fired.clone(),
        });
    }

    /// May some dispatch of the program fire an event a listener hearing
    /// `hears` hears, whatever its target? With `hears` [`Events::Any`]:
    /// does any body dispatch.
    pub(crate) fn reach(&self, hears: &Events) -> bool {
        self.reach_on(&Ear::on(Kinds::ALL, hears.clone()))
    }

    /// May some dispatch of the program fire an event a listener with the
    /// ear `ear` hears?
    pub(crate) fn reach_on(&self, ear: &Ear) -> bool {
        self.0.as_ref().is_some_and(|fired| fired.reaches(ear))
    }
}

/// The `change` a text control fires when it loses the focus after the user
/// edited it, which a focus move fires: a native `change` listener hears it,
/// React DOM's `onChange` never does — `ChangeEventPlugin` takes a `change`
/// only through `getInstIfValueChanged` (react-dom 19.3.1, line 3719), true
/// only when the value differs from the tracker's (`updateValueIfChanged`,
/// line 1790), which the `input` events of that edit already moved (line
/// 3769) and a programmatic write moves too (`trackValueOnNode`, line 1738).
/// No name an event can be registered under.
const BLUR_CHANGE: &str = "\u{0}change on blur";

/// React DOM's `simpleEventPluginEvents` (react-dom 19.3.1,
/// `cjs/react-dom-client.development.js` lines 28109-28113, with the
/// `scrollEnd` it pushes): prop `on` + `Name` hears the native event `name`,
/// lowercased.
const SIMPLE_EVENTS: &[&str] = &[
    "abort",
    "auxClick",
    "beforeToggle",
    "cancel",
    "canPlay",
    "canPlayThrough",
    "click",
    "close",
    "contextMenu",
    "copy",
    "cut",
    "drag",
    "dragEnd",
    "dragEnter",
    "dragExit",
    "dragLeave",
    "dragOver",
    "dragStart",
    "drop",
    "durationChange",
    "emptied",
    "encrypted",
    "ended",
    "error",
    "fullscreenChange",
    "fullscreenError",
    "gotPointerCapture",
    "input",
    "invalid",
    "keyDown",
    "keyPress",
    "keyUp",
    "load",
    "loadedData",
    "loadedMetadata",
    "loadStart",
    "lostPointerCapture",
    "mouseDown",
    "mouseMove",
    "mouseOut",
    "mouseOver",
    "mouseUp",
    "paste",
    "pause",
    "play",
    "playing",
    "pointerCancel",
    "pointerDown",
    "pointerMove",
    "pointerOut",
    "pointerOver",
    "pointerUp",
    "progress",
    "rateChange",
    "reset",
    "resize",
    "seeked",
    "seeking",
    "stalled",
    "submit",
    "suspend",
    "timeUpdate",
    "touchCancel",
    "touchEnd",
    "touchStart",
    "volumeChange",
    "scroll",
    "toggle",
    "touchMove",
    "waiting",
    "wheel",
    "scrollEnd",
];

/// The events a focus move fires before it returns: `focus` and `focusin`
/// where it lands, `blur` and `focusout` where it leaves, and `change` there
/// when an edited control loses it ([`BLUR_CHANGE`]) — the HTML Standard's
/// focusing steps and focus update steps (`interaction.html#focusing-steps`,
/// `#focus-update-steps`). No `scroll`: a scroll of the viewport or of an
/// element only appends to the document's *pending scroll events* (CSSOM
/// View, `#scrolling-events`: "append (element, "scroll") to doc's pending
/// scroll events"), which the event loop fires when it updates the rendering
/// (HTML, `webappapis.html#update-the-rendering`: "run the scroll steps"),
/// never inside the call; `resize` likewise ("run the resize steps").
const FOCUS_MOVE: &[&str] = &["focus", "focusin", "blur", "focusout", BLUR_CHANGE];

/// The events a form submission fires before it returns (#427), whoever
/// starts it — `requestSubmit()`, a submit button's activation — read in the
/// HTML Standard's form submission algorithm
/// (`form-control-infrastructure.html#concept-form-submit`):
///
/// - unless no-validate, it "interactively validate[s] the constraints":
///   "firing an event named `invalid` at field" for each invalid control
///   (`#statically-validate-the-constraints`), then "user agents may focus
///   one of those elements … by running the focusing steps"
///   (`#interactively-validate-the-constraints`) — [`FOCUS_MOVE`];
/// - "firing an event named `submit` at form using SubmitEvent";
/// - "constructing the entry list", which fires "an event named `formdata`
///   at form" (`#constructing-the-form-data-set`);
/// - for method `dialog`, "close the dialog" (`interactive-elements.html
///   #close-the-dialog`): "fire an event named `beforetoggle`" and the
///   focusing steps on the previously focused element; its `toggle` and
///   `close` are queued ("queue a dialog toggle event task", "queue an
///   element task … to fire an event named close");
/// - any other method "plan[s] to navigate", which queues the navigation
///   ("queue an element task on the DOM manipulation task source … navigate"):
///   nothing of it fires inside the call.
///
/// A disconnected form "cannot navigate" (`links.html#cannot-navigate`) and
/// submits nothing; the set is the bound, not a claim that it fires.
const SUBMISSION: &[&str] = &["invalid", "submit", "formdata", "beforetoggle"];

/// The events a `click` dispatch may fire before it returns (#427): the
/// `click` itself along the target's path, then the activation behaviour of
/// the activation target. `click()` "fire[s] a synthetic pointer event named
/// click at this element" and nothing else (`interaction.html#dom-click`;
/// `webappapis.html#fire-a-synthetic-pointer-event`: one PointerEvent, so no
/// `pointerdown`, `mousedown`, `mouseup` nor key event). DOM's dispatch
/// (`dom.spec.whatwg.org/#concept-event-dispatch`) sets the activation target
/// to the target or the first ancestor "that has activation behavior" when
/// "event is a MouseEvent object and event's type attribute is "click"", runs
/// its legacy-pre-activation behaviour before the listeners and its
/// activation behaviour after them, before dispatch returns. The elements
/// the HTML Standard gives an activation behaviour, and what each fires
/// synchronously:
///
/// - checkbox and radio `input`s (`input.html#checkbox-state-(type=checkbox)`,
///   `#radio-button-state-(type=radio)`): "fire an event named `input`" and
///   "fire an event named `change`" (only if connected);
/// - submit and image buttons, a `button` in the Submit state
///   (`#submit-button-state-(type=submit)`, `#image-button-state-(type=image)`,
///   `form-elements.html#the-button-element`): "submit the element's form
///   owner" — [`SUBMISSION`];
/// - reset buttons (`#reset-button-state-(type=reset)`, the `button`'s Reset
///   state): "reset the form owner", "firing an event named `reset` at form"
///   (`form-control-infrastructure.html#concept-form-reset`); its controls'
///   reset "do not cause `input` events to fire";
/// - a `button` with `commandfor` (`#the-button-element`): "firing an event
///   named `command` at target", then the show / hide popover algorithms
///   (`popover.html#show-popover`, `#hide-popover-algorithm`: "firing an event
///   named `beforetoggle`", the popover focusing steps or the focus restored,
///   "queue a popover toggle event task") or the dialog's command steps
///   (`interactive-elements.html`: show a modal dialog — `beforetoggle`, the
///   dialog focusing steps; close the dialog — `beforetoggle`, the focus
///   restored; request to close — the close watcher's cancel action, "firing
///   an event named `cancel` at dialog", then close);
/// - a `button` or button `input` with `popovertarget`
///   (`popover.html#popover-target-attribute-activation-behavior`): the same
///   show / hide popover algorithms;
/// - `a` and `area` with an `href` (`links.html#links-created-by-a-and-area-elements`):
///   download or follow the hyperlink, which navigates
///   (`browsing-the-web.html#beginning-navigation`): "firing a
///   push/replace/reload navigate event at navigation" (`navigate`, and
///   `navigateerror` and `abort` when it aborts the ongoing one,
///   `nav-history-apis.html#abort-the-ongoing-navigation`); a fragment
///   navigation runs synchronously (`#navigate-fragid`: "same-event-loop
///   fragment navigations need to take effect synchronously") and updates the
///   document, which fires `popstate` (`#update-document-for-history-step-application`)
///   and the navigation API's `currententrychange` and `dispose`
///   (`#update-the-navigation-api-entries-for-a-same-document-navigation`);
///   its `hashchange` and the scroll to the fragment are queued, and a
///   cross-document navigation's `beforeunload` is checked "in parallel";
/// - `summary` (`interactive-elements.html#the-summary-element`): toggles its
///   `details`' `open` attribute, whose `toggle` is queued ("queue a details
///   toggle event task") — nothing synchronous;
/// - file, color and date-like `input`s: "show the picker, if applicable";
///   the selection's `input` and `change` are queued
///   (`input.html#file-upload-state-(type=file)`: "queue an element task …
///   fire an event named input") — nothing synchronous;
/// - `label` (`forms.html#the-label-element`): the Standard leaves its
///   activation behaviour to "the platform's label behavior". Engines click
///   the labeled control and may focus it: the control's activation, above,
///   and [`FOCUS_MOVE`]. This one premise is the Standard's silence, written
///   in `docs/limitations.md`.
///
/// Every focus move above fires [`FOCUS_MOVE`]. Any event not listed is
/// fired later, by a task, or by the user: an event handler's time.
const ACTIVATION: &[&str] = &[
    "click",
    "input",
    "change",
    "reset",
    "command",
    "beforetoggle",
    "cancel",
];

/// The events a navigation fires before the call that starts it returns
/// (`a` and `area` activation above; `Location`'s methods and setters,
/// `navigation.navigate()` and `reload()`, below): the navigation API's
/// `navigate` ("firing a push/replace/reload navigate event",
/// `browsing-the-web.html#beginning-navigation`), `navigateerror` and the
/// signal's `abort` when it aborts the ongoing one
/// (`nav-history-apis.html#abort-the-ongoing-navigation`), and for a fragment
/// navigation, which runs synchronously (`#navigate-fragid`), `popstate`
/// (`#update-document-for-history-step-application`) and `currententrychange`
/// and `dispose` (`#update-the-navigation-api-entries-for-a-same-document-navigation`).
/// `hashchange`, the scroll to the fragment, a cross-document navigation's
/// `beforeunload` ("in parallel") and `unload` / `load` are later.
///
/// Where they fire: `navigate`, `navigateerror` and `currententrychange` at
/// the window's `navigation`, `dispose` at a `NavigationHistoryEntry` of it,
/// `popstate` at the window (`#fire-a-push/replace/reload-navigate-event`,
/// `#update-the-navigation-api-entries-for-a-same-document-navigation`,
/// `#update-document-for-history-step-application`: "fire an event named
/// popstate at document's relevant global object") — [`Kind::Window`]; the
/// `abort` at the navigate event's `AbortSignal` ("signal abort" on the
/// ongoing navigate event's signal) — [`Kind::Other`].
const NAVIGATION: &[&str] = &[
    "navigate",
    "navigateerror",
    "abort",
    "popstate",
    "currententrychange",
    "dispose",
];

/// [`NAVIGATION`] at the targets its events fire at.
fn navigation() -> Effect {
    let at_window: Vec<&str> = NAVIGATION
        .iter()
        .copied()
        .filter(|e| *e != "abort")
        .collect();
    Effect::at(Kinds::WINDOW, Events::of(&at_window))
        .join(&Effect::at(Kinds::OTHER, Events::of(&["abort"])))
}

/// What a [`DOM_METHODS`] entry fires: its events, grouped by the interface
/// whose method of that name fires them and by the kinds of target they
/// fire at.
type MethodEvents = &'static [(Owner, Kinds, &'static [&'static str])];

/// The interface a method of the table belongs to: the receivers that may
/// run it ([`Root::owns`]). `Other`: an `XMLHttpRequest`, an
/// `AbortController`, a `FileReader` or a `CloseWatcher`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    Element,
    Document,
    Window,
    Location,
    History,
    Navigation,
    Other,
}

/// The other DOM methods that fire events before they return (#428), by
/// name and by the interface whose method it is ([`Owner`]) — a receiver the
/// analysis does not know runs the union of what every interface's method of
/// that name fires, one it knows only its own ([`Root::owns`]) — each with
/// the events its steps fire synchronously, read in the Standards
/// (`scratch/S51/spec/`).
/// Every event a method's steps queue (a task, a media element task, a
/// pending event list flushed when the rendering updates) is a user's or
/// the browser's later, and is not listed.
///
/// - `reset()` (`HTMLFormElement`, `forms.html#dom-form-reset`): "Reset the
///   form element" → "firing an event named `reset` at form"
///   (`form-control-infrastructure.html#concept-form-reset`).
/// - `submit()` (`#dom-form-submit`): submits "with submitted from submit()
///   method set to true", which skips the validation and the `submit` event
///   (`#concept-form-submit`: "If submitted from submit() method is false"),
///   but "constructing the entry list" fires `formdata`, and method `dialog`
///   closes the dialog ([`SUBMISSION`]'s `beforetoggle`, a focus move).
/// - `checkValidity()` (forms, controls, `ElementInternals`): "statically
///   validate the constraints" → "firing an event named `invalid`"
///   (`#statically-validate-the-constraints`); `reportValidity()`:
///   "interactively validate", which may also run the focusing steps.
/// - `showPopover()`, `hidePopover()`, `togglePopover()`
///   (`popover.html`): the show / hide popover algorithms — "firing an event
///   named `beforetoggle`" at it and at each popover "hide popovers until"
///   closes, the popover focusing steps or the focus restored; `toggle` is
///   "Queue a popover toggle event task".
/// - `show()`, `showModal()` (`HTMLDialogElement`,
///   `interactive-elements.html`): `beforetoggle`, the dialog focusing
///   steps; `close()`: "close the dialog" — `beforetoggle`, the focus
///   restored, `close` queued ("Queue an element task … to fire an event
///   named close"); `requestClose()`: the close watcher's cancel action,
///   "firing an event named `cancel`", then close. A `CloseWatcher`'s
///   `close()` and `requestClose()` (`interaction.html#close-watcher-request-close`)
///   run its close action, "fire an event named `close` at this", and its
///   cancel action (`cancel`). `document.close()` ends the script-created
///   parser, updating the readiness (`readystatechange`).
/// - `abort()`: `AbortController`'s "signal abort" → "Fire an event named
///   `abort` at signal" (DOM `#abortsignal-signal-abort`, `run the abort
///   steps`); `XMLHttpRequest`'s → "the request error steps": "Fire an event
///   named `readystatechange`", "fire a progress event named `abort`",
///   "`loadend`" (XHR `#the-abort()-method`); `FileReader`'s → "Fire a
///   progress event called `abort`", "`loadend`" (File API). An
///   `IDBTransaction`'s `abort()` queues its events ("Queue a database task
///   … Fire an event named abort").
/// - `open()`: `XMLHttpRequest`'s "fire an event named `readystatechange`";
///   `document.open()` updates the readiness (`readystatechange`);
///   `window.open()` fires nothing in this document.
/// - `send()`: `XMLHttpRequest`'s "Fire a progress event named `loadstart`"
///   (asynchronous request) or, synchronous, "handle response end-of-body":
///   `readystatechange`, `load`, `loadend` (errors throw).
/// - `write()`, `writeln()` (`dynamic-markup-insertion.html`): the parser
///   processes the markup (`readystatechange` when it opens the document);
///   a script it runs is code the analysis does not see.
/// - `stop()` (`Window`): "stop loading" → abort the ongoing navigation
///   (`navigateerror`, `abort`). `print()`: "fire an event named
///   `beforeprint`", print, "`afterprint`" (`timers-and-user-prompts.html`).
/// - `pushState()`, `replaceState()` (`nav-history-apis.html`): "firing a
///   push/replace/reload navigate event" (`navigate`) and "the URL and
///   history update steps" (`currententrychange`, `dispose`; "it does not
///   cause a hashchange event", no `popstate`). `back()`, `forward()`,
///   `go()` traverse through the session history traversal queue: later.
/// - `assign()`, `replace()`, `reload()` (`Location`), `navigate()`,
///   `reload()` (`Navigation`): a navigation ([`NAVIGATION`]);
///   `updateCurrentEntry()`: `currententrychange`. `traverseTo()`, `back()`,
///   `forward()` are later.
/// - `execCommand()` (the Editing draft, `execcommand.html`): "Fire an event
///   named `beforeinput`", the command, `input`; the clipboard commands fire
///   `copy`, `cut` or `paste` (Clipboard API: "trigger the corresponding
///   action").
///
/// Methods whose steps fire nothing before they return, so no entry:
/// `select()` and `setSelectionRange()` ("queue an element task … select"),
/// a media element's `play()`, `pause()` and `load()` (every event "Queue a
/// media element task"), `scrollIntoView()` / `scrollTo()` (pending scroll
/// events), `remove()` of the focused element (the synchronous fixup "will
/// not fire blur or change events", `webappapis.html`), `postMessage()` and
/// `BroadcastChannel` (a task), `localStorage.setItem()` (`storage` fires in
/// the *other* documents, a task), a `Selection`'s methods
/// (`selectionchange` queued), `requestFullscreen()` / `exitFullscreen()`
/// (pending fullscreen events), an `Animation`'s `finish()` / `cancel()`
/// (the pending animation event queue), a `WebSocket`'s or a
/// `Notification`'s `close()` (a task), `details.open = …` ("queue a
/// details toggle event task").
///
/// Where each fires ([`Kind`]), read in the same steps: at an element —
/// the form (`reset`, `formdata`, `submit`), a control (`invalid`), the
/// popover or the dialog (`beforetoggle`, the dialog's `cancel`), the
/// editing host or the focused node (`beforeinput`, `input`, the clipboard
/// events: "fire … at the focused node or, if none, the body"), and every
/// focus move; at a `CloseWatcher` (its `cancel`, `close`), an
/// `AbortSignal`, an `XMLHttpRequest` or a `FileReader` — [`Kind::Other`];
/// at the document (`document.open()`, `close()`, `write()`: "update the
/// current document readiness", "fire an event named readystatechange at
/// document"); at the window or its `navigation` (`print()`: "fire an event
/// named beforeprint at window"; the navigation events, [`navigation`]).
const DOM_METHODS: &[(&str, MethodEvents)] = &[
    ("reset", &[(Owner::Element, Kinds::ELEMENT, &["reset"])]),
    (
        "submit",
        &[
            (
                Owner::Element,
                Kinds::ELEMENT,
                &["formdata", "beforetoggle"],
            ),
            (Owner::Element, Kinds::ELEMENT, FOCUS_MOVE),
        ],
    ),
    (
        "checkValidity",
        &[(Owner::Element, Kinds::ELEMENT, &["invalid"])],
    ),
    (
        "reportValidity",
        &[
            (Owner::Element, Kinds::ELEMENT, &["invalid"]),
            (Owner::Element, Kinds::ELEMENT, FOCUS_MOVE),
        ],
    ),
    ("showPopover", POPOVER),
    ("hidePopover", POPOVER),
    ("togglePopover", POPOVER),
    ("show", POPOVER),
    ("showModal", POPOVER),
    (
        "close",
        &[
            (Owner::Element, Kinds::ELEMENT, &["beforetoggle", "cancel"]),
            (Owner::Element, Kinds::ELEMENT, FOCUS_MOVE),
            (Owner::Other, Kinds::OTHER, &["cancel", "close"]),
            (Owner::Document, Kinds::DOCUMENT, &["readystatechange"]),
        ],
    ),
    (
        "requestClose",
        &[
            (Owner::Element, Kinds::ELEMENT, &["beforetoggle", "cancel"]),
            (Owner::Element, Kinds::ELEMENT, FOCUS_MOVE),
            (Owner::Other, Kinds::OTHER, &["cancel", "close"]),
        ],
    ),
    (
        "abort",
        &[(
            Owner::Other,
            Kinds::OTHER,
            &["abort", "readystatechange", "loadend"],
        )],
    ),
    (
        "open",
        &[
            (Owner::Other, Kinds::OTHER, &["readystatechange"]),
            (Owner::Document, Kinds::DOCUMENT, &["readystatechange"]),
        ],
    ),
    (
        "send",
        &[(
            Owner::Other,
            Kinds::OTHER,
            &["loadstart", "readystatechange", "load", "loadend"],
        )],
    ),
    (
        "write",
        &[(Owner::Document, Kinds::DOCUMENT, &["readystatechange"])],
    ),
    (
        "writeln",
        &[(Owner::Document, Kinds::DOCUMENT, &["readystatechange"])],
    ),
    (
        "stop",
        &[
            (Owner::Window, Kinds::WINDOW, &["navigateerror"]),
            (Owner::Window, Kinds::OTHER, &["abort"]),
        ],
    ),
    (
        "print",
        &[(Owner::Window, Kinds::WINDOW, &["beforeprint", "afterprint"])],
    ),
    ("pushState", HISTORY_UPDATE),
    ("replaceState", HISTORY_UPDATE),
    (
        "updateCurrentEntry",
        &[(Owner::Navigation, Kinds::WINDOW, &["currententrychange"])],
    ),
    (
        "execCommand",
        &[(
            Owner::Document,
            Kinds::ELEMENT,
            &["beforeinput", "input", "copy", "cut", "paste"],
        )],
    ),
];

/// A popover's or a dialog's showing or hiding method.
const POPOVER: MethodEvents = &[
    (Owner::Element, Kinds::ELEMENT, &["beforetoggle"]),
    (Owner::Element, Kinds::ELEMENT, FOCUS_MOVE),
];

/// `pushState()`, `replaceState()`.
const HISTORY_UPDATE: MethodEvents = &[(
    Owner::History,
    Kinds::WINDOW,
    &["navigate", "currententrychange", "dispose"],
)];

/// The methods that navigate ([`navigation`]), with the interfaces whose
/// method of that name does: `Location`'s `assign()`, `replace()`,
/// `reload()`; `Navigation`'s `navigate()`, `reload()`.
const NAVIGATING_METHODS: &[(&str, &[Owner])] = &[
    ("assign", &[Owner::Location]),
    ("replace", &[Owner::Location]),
    ("reload", &[Owner::Location, Owner::Navigation]),
    ("navigate", &[Owner::Navigation]),
];

/// The `Location` members whose setters navigate (`nav-history-apis.html`,
/// "the Location object": each setter's steps end in "Location-object
/// navigate"), and `location` itself (`window.location = url`): a write to a
/// member of one of these names fires [`NAVIGATION`] before it returns, as
/// the matching method does.
pub(crate) const NAVIGATING_SETTERS: &[&str] = &[
    "href", "hash", "search", "pathname", "host", "hostname", "port", "protocol", "location",
];

/// The window functions a bare call reaches (`focus()`, `print()`,
/// `stop()`, `dispatchEvent(…)`), as their methods do.
const GLOBAL_DISPATCHERS: &[&str] = &["dispatchEvent", "focus", "print", "stop"];

/// The DOM element methods that fire events before they return.
const DISPATCHING_METHODS: &[&str] = &[
    "dispatchEvent",
    "emit",
    "click",
    "focus",
    "blur",
    "requestSubmit",
];

/// The events a call with callee `fn_` and arguments `args` fires before it
/// returns, `None` when it fires none.
///
/// - `focus()` and `blur()` move the focus ([`FOCUS_MOVE`]).
/// - `click()` and a dispatched `click` fire the `click` and what the
///   activation behaviour of any element kind fires before it returns
///   ([`ACTIVATION`], with [`SUBMISSION`] and [`FOCUS_MOVE`]): the target's
///   kind is not read (#427).
/// - `requestSubmit()` submits the form ([`SUBMISSION`], [`FOCUS_MOVE`];
///   `forms.html#dom-form-requestsubmit`: "submit this form element, from
///   submitter").
/// - `dispatchEvent(new XEvent("name"))` fires `name`, and only it: a
///   dispatched event runs no default action but a `click`'s activation
///   behaviour, above.
/// - Every other DOM method that dispatches before it returns fires its own
///   cited events ([`DOM_METHODS`], #428), and so do the window functions a
///   bare call reaches (`print()`, `stop()`, `focus()`).
/// - Every other dispatch fires any event: a `dispatchEvent` of a value, or
///   an `emit`, names no event the analysis knows.
///
/// Each at the targets it fires at ([`Effect`]): an element's method at
/// elements, the methods of [`DOM_METHODS`] where their entry says, a
/// `dispatchEvent` at its receiver ([`Root`]: the window or the document
/// when the call's names say so, any kind otherwise), an `emit` anywhere.
///
/// `valued`: the strings the call relation read the dispatched event's name
/// as, at every evaluation (#419), which say more than its spelling does.
pub(crate) fn fired_events(
    fn_: &Expr,
    args: &[Expr],
    consts: Consts<'_>,
    root: Root,
    valued: Option<&std::collections::BTreeSet<String>>,
) -> Option<Effect> {
    let name = match fn_.peel_ts() {
        Expr::Var(name) if GLOBAL_DISPATCHERS.contains(&name.as_str()) => name.as_str(),
        Expr::FieldAccess { field, .. }
            if DISPATCHING_METHODS.contains(&field.as_str())
                || DOM_METHODS.iter().any(|(m, _)| m == field)
                || NAVIGATING_METHODS.iter().any(|(m, _)| m == field) =>
        {
            field.as_str()
        }
        _ => return None,
    };
    let bare = matches!(fn_.peel_ts(), Expr::Var(_));
    if let Some((_, owners)) = NAVIGATING_METHODS.iter().find(|(m, _)| *m == name) {
        return owners.iter().any(|o| root.owns(*o)).then(navigation);
    }
    if let Some((_, parts)) = DOM_METHODS.iter().find(|(m, _)| *m == name) {
        return parts
            .iter()
            .filter(|(owner, ..)| root.owns(*owner))
            .map(|(_, at, events)| Effect::at(*at, Events::of(events)))
            .reduce(|a, b| a.join(&b));
    }
    let element = |events: &[&str]| Effect::at(Kinds::ELEMENT, Events::of(events));
    let click = || element(&[ACTIVATION, SUBMISSION, FOCUS_MOVE].concat()).join(&navigation());
    let receiver = match bare {
        true => Kinds::WINDOW.union(root.kinds()),
        false => root.kinds(),
    };
    let on_element = root.owns(Owner::Element);
    Some(match name {
        // `window.focus()`: the focusing steps of the viewport, whose focus
        // update steps fire `focus` at the window ("if entry is a Document
        // object, fire … at the Document's relevant global object"), and
        // the blur of the element that held the focus.
        "focus" if bare || root == Root::Window => {
            element(FOCUS_MOVE).join(&Effect::at(Kinds::WINDOW, Events::of(&["focus"])))
        }
        "focus" | "blur" | "click" | "requestSubmit" if !on_element => return None,
        "focus" | "blur" => element(FOCUS_MOVE),
        "click" => click(),
        "requestSubmit" => element(&[SUBMISSION, FOCUS_MOVE].concat()),
        "dispatchEvent" if receiver == Kinds::NONE => return None,
        // A platform object the receiver surely is has no `emit`.
        "emit" if !matches!(root, Root::Bound | Root::Unknown) => return None,
        "dispatchEvent" => match args.first().map(Expr::peel_ts) {
            Some(Expr::New { fn_, args, .. }) => match (fn_.peel_ts(), args.first()) {
                (Expr::Var(c), Some(name)) if c.ends_with("Event") => {
                    let named = match valued {
                        Some(names) => Events::of_values(names),
                        None => Events::named(Some(name), consts),
                    };
                    match named {
                        Events::Of(names) if names.iter().any(|n| n == "click") => {
                            click().join(&Effect::at(receiver, Events::Of(names)))
                        }
                        named => Effect::at(receiver, named),
                    }
                }
                _ => Effect::at(receiver, Events::Any),
            },
            _ => Effect::at(receiver, Events::Any),
        },
        _ => Effect::any(),
    })
}

/// What the receiver of a call is, for a bare call the window, as far as
/// the names where the call is evaluated tell (#428): the call relation
/// keeps it ([`crate::engine::calls::Targets::root`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Root {
    /// The window: `window`, `self` or `globalThis` read free, or a bare
    /// name read free.
    Window,
    /// The document: `document` or `window.document`, read free.
    Document,
    /// The window's `Location`: `location`, `window.location` or
    /// `document.location`, read free.
    Location,
    /// The window's `History`: `history` or `window.history`, read free.
    History,
    /// The window's `Navigation`: `navigation` or `window.navigation`, read
    /// free.
    Navigation,
    /// `navigator` read free, or an object read off it
    /// (`navigator.clipboard`): no interface of the table.
    Navigator,
    /// Another receiver, or a bare name a binding of the program holds.
    Bound,
    /// No evaluation said: a reading of the syntax alone.
    Unknown,
}

impl Root {
    /// The kinds of target the receiver may be: none for a `Location` or a
    /// `History`, which are no event targets.
    pub(crate) fn kinds(self) -> Kinds {
        match self {
            Root::Window | Root::Navigation => Kinds::WINDOW,
            Root::Document => Kinds::DOCUMENT,
            Root::Location | Root::History => Kinds::NONE,
            Root::Navigator => Kinds::OTHER,
            Root::Bound | Root::Unknown => Kinds::ALL,
        }
    }

    /// May the receiver run the method of `owner` of a name: is it an
    /// object of that interface, or one the analysis does not know?
    pub(crate) fn owns(self, owner: Owner) -> bool {
        match self {
            Root::Window => owner == Owner::Window,
            Root::Document => owner == Owner::Document,
            Root::Location => owner == Owner::Location,
            Root::History => owner == Owner::History,
            Root::Navigation => owner == Owner::Navigation,
            Root::Navigator => false,
            Root::Bound | Root::Unknown => true,
        }
    }

    /// The receiver `obj` of a method call, as its names tell where `free`
    /// says which names are the globals: the window, the document, their
    /// `location`, `history`, `navigation`, or `navigator` and what is read
    /// off it; [`Root::Bound`] otherwise.
    pub(crate) fn of_receiver(obj: &Expr, free: &dyn Fn(&str) -> bool) -> Root {
        let global = |e: &Expr, names: &[&str]| matches!(e.peel_ts(), Expr::Var(v) if names.contains(&v.as_str()) && free(v));
        let window = |e: &Expr| global(e, &["window", "self", "globalThis"]);
        let document = |e: &Expr| {
            global(e, &["document"])
                || matches!(e.peel_ts(), Expr::FieldAccess { obj, field } if field == "document" && window(obj))
        };
        let member = |e: &Expr, name: &str, of_document: bool| {
            global(e, &[name])
                || matches!(e.peel_ts(), Expr::FieldAccess { obj, field }
                    if field == name && (window(obj) || of_document && document(obj)))
        };
        fn navigator(e: &Expr, global: &dyn Fn(&Expr) -> bool) -> bool {
            global(e)
                || matches!(e.peel_ts(), Expr::FieldAccess { obj, .. } if navigator(obj, global))
        }
        match obj {
            o if window(o) => Root::Window,
            o if document(o) => Root::Document,
            o if member(o, "location", true) => Root::Location,
            o if member(o, "history", false) => Root::History,
            o if member(o, "navigation", false) => Root::Navigation,
            o if navigator(o, &|e| {
                global(e, &["navigator"])
                    || matches!(e.peel_ts(), Expr::FieldAccess { obj, field } if field == "navigator" && window(obj))
            }) =>
            {
                Root::Navigator
            }
            _ => Root::Bound,
        }
    }
}

/// The events a write of the member `field` of an object — `field` the
/// member, or `location` itself for a write of a name — fires before it
/// returns, `None` when it fires none: a navigating `Location` setter
/// ([`NAVIGATING_SETTERS`]) fires a navigation (#428). The receiver's kind is
/// not read: an `a.href = …` counts.
pub(crate) fn fired_by_write(field: &str) -> Option<Effect> {
    NAVIGATING_SETTERS.contains(&field).then(navigation)
}

/// The language's namespaces, and the globals whose prototypes a primitive's
/// methods are read off, that [`language_receiver`] reads a receiver as.
pub(crate) const LANGUAGE_GLOBALS: &[&str] = &[
    "Object", "String", "Number", "Boolean", "JSON", "Math", "Reflect",
];

/// Is the receiver `obj` of a method call, as spelled, surely no DOM object,
/// so that a dispatching method's name on it names the language's method
/// (#428)? A primitive literal (a template literal is a string), or a
/// namespace of the language (`Object.assign`) — while `language` says the
/// global is the language's: a name nothing binds, no file binds or writes
/// into ([`crate::engine::ModuleScope::builtin_global`]). A primitive's
/// method is its prototype's or `Object.prototype`'s.
pub(crate) fn language_receiver(obj: &Expr, language: &dyn Fn(&str) -> bool) -> bool {
    use crate::ir::expr::Prim;
    match obj.peel_ts() {
        e if surely_string(e) => primitive_receiver("string", language),
        Expr::Lit(Prim::Int(_) | Prim::Float(_)) => primitive_receiver("number", language),
        Expr::Lit(Prim::Bool(_)) => primitive_receiver("boolean", language),
        Expr::Var(v) => LANGUAGE_GLOBALS.contains(&v.as_str()) && language(v),
        _ => false,
    }
}

/// A receiver whose `typeof` is `typeof_name` is a primitive whose methods
/// are the language's, for [`language_receiver`] reading a value rather
/// than a spelling.
pub(crate) fn primitive_receiver(typeof_name: &str, language: &dyn Fn(&str) -> bool) -> bool {
    let proto = match typeof_name {
        "string" => "String",
        "number" => "Number",
        "boolean" => "Boolean",
        _ => return false,
    };
    language(proto) && language("Object")
}

/// A string literal, or a `+` with one for an operand (a template literal).
fn surely_string(e: &Expr) -> bool {
    use crate::ir::expr::{BinOp, Prim};
    match e.peel_ts() {
        Expr::Lit(Prim::String(_)) => true,
        Expr::BinOp {
            op: BinOp::Add,
            lhs,
            rhs,
        } => surely_string(lhs) || surely_string(rhs),
        _ => false,
    }
}

/// What the call `node.method()` fires, `fired` its events
/// ([`fired_events`]), when the analysis knows `node` is one of the host
/// elements `targets` (props sites, sorted):
///
/// - `focus()` runs the focus update steps (HTML Standard, "focus update
///   steps"): `blur` and `focusout` at the element that held the focus — any
///   element of the page, so they reach anywhere, with the `change` of an
///   edited control — then `focus` and `focusin` at the target, which reach
///   its propagation path only.
/// - `blur()` runs the unfocusing steps: `blur` and `focusout` at the
///   target, and the focus moves to the viewport (the body), which is no
///   element of the program: nothing fires anywhere else.
/// - Any other call fires its events anywhere: a click's activation
///   behaviour fires them at the form, a label's control, a popover's or
///   command's target, the navigation, none of which is on the target's
///   path.
pub(crate) fn on_node(method: &str, fired: Effect, mut targets: Vec<ExprId>) -> Fired {
    targets.sort();
    targets.dedup();
    let elsewhere = match method {
        "focus" => Events::of(&["blur", "focusout", BLUR_CHANGE]),
        "blur" => Events::Of(Vec::new()),
        _ => return Fired::anywhere(fired),
    };
    Fired {
        events: fired,
        narrowed: Some((elsewhere, targets)),
    }
}

/// One listener position ([module docs](self)).
#[derive(Debug, Clone)]
pub(crate) struct Listener {
    /// The component whose walk read it, whose syntax its value is.
    pub owner: crate::ir::ComponentId,
    /// Where the call relation keeps what the listener holds (ADR-047): the
    /// element's props and the prop's position, the registering call and
    /// the argument's, the left hook's site and the argument's.
    pub anchor: (ExprId, usize),
    /// The value written there.
    pub value: Expr,
    /// The site of the one function literal of an options object there that
    /// is the listener (`useDropzone({ onDrop })`); `None` when the whole
    /// value is.
    pub member: Option<ExprId>,
    /// The events it hears, by the kind of target it is registered on: an
    /// event reaches it only from a target whose path passes through one
    /// where it hears that event ([`Effect::reaches`]).
    pub ear: Ear,
    /// A host element's `on*` prop: the element's props allocation site, and
    /// whether it is a leaf — no child but literal text, no spread, no
    /// `children` prop — which contains no other node ([`Fired::narrowed`]).
    pub element: Option<(ExprId, bool)>,
}

/// What a dispatching call fires, and where (#407).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Fired {
    /// The events it fires, at the targets it fires them at.
    pub events: Effect,
    /// A dispatch on a node the analysis knows — one of these host
    /// elements, by props site, sorted — fires its element events on that
    /// node's propagation path, and only the first set at other elements. An
    /// event on a node reaches only that node, its ancestors, the document
    /// and the window (DOM Standard, "dispatch", the event path); a leaf
    /// element contains no node, so a leaf that is not the target is on no
    /// path but its own: its listeners hear only what fires anywhere.
    pub narrowed: Option<(Events, Vec<ExprId>)>,
}

impl Fired {
    /// `events` fired where the analysis does not know the target node.
    pub(crate) fn anywhere(events: Effect) -> Fired {
        Fired {
            events,
            narrowed: None,
        }
    }

    /// Does `l` hear any of it?
    fn reaches(&self, l: &Listener) -> bool {
        match (&self.narrowed, l.element) {
            (Some((elsewhere, targets)), Some((site, true))) if !targets.contains(&site) => {
                let mut events = self.events.clone();
                events.0[Kind::Element as usize] = Some(elsewhere.clone());
                events.reaches(&l.ear)
            }
            _ => self.events.reaches(&l.ear),
        }
    }
}

/// Every listener position of the program the writer walks read, once each,
/// what each runs when a dispatch reaches it, and what a dispatch runs.
#[derive(Default)]
pub struct Listeners {
    list: Vec<Listener>,
    keys: HashSet<((ExprId, usize), Option<ExprId>)>,
    /// What each position runs, by index ([`crate::engine::setters::run_listeners`]).
    pub(crate) runs: Vec<ListenerRun>,
    /// What a dispatch of these events in this class runs, once per program.
    pub(crate) dispatched: RefCell<HashMap<(Fired, WalkClass), Rc<Dispatched>>>,
}

impl std::fmt::Debug for Listeners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Listeners")
            .field("list", &self.list)
            .field("runs", &self.runs.len())
            .finish()
    }
}

impl Listeners {
    /// Every position, in the order they were added.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Listener> {
        self.list.iter()
    }

    /// Add the positions of `heard` this table does not hold yet.
    pub(crate) fn extend(&mut self, heard: impl IntoIterator<Item = Listener>) {
        for l in heard {
            if self.keys.insert((l.anchor, l.member)) {
                self.list.push(l);
            }
        }
    }

    /// The listeners a dispatch firing `fired` may reach, with their index.
    pub(crate) fn reached_by(&self, fired: &Fired) -> Vec<(usize, &Listener)> {
        self.list
            .iter()
            .enumerate()
            .filter(|(_, l)| fired.reaches(l))
            .collect()
    }

    /// How many positions the table holds.
    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`super::fired_events`] read from the syntax alone.
    fn fired_events(fn_: &Expr, args: &[Expr], consts: Consts<'_>) -> Option<Effect> {
        super::fired_events(fn_, args, consts, Root::Unknown, None)
    }

    impl Effect {
        /// May it reach a listener of `hears` on any target?
        fn meets(&self, hears: &Events) -> bool {
            self.reaches(&Ear::on(Kinds::ALL, hears.clone()))
        }
    }

    /// DOM's dispatch: an event fired at a target of a kind reaches the
    /// listeners on the objects of its path (`get the parent`): a node's
    /// ancestors, the document, the window; the document's window; nothing
    /// past the window or another target (#428).
    #[test]
    fn an_event_reaches_the_listeners_on_its_path_only() {
        let hears = Events::of(&["x"]);
        let rows = [
            (Kinds::ELEMENT, [true, true, true, false]),
            (Kinds::DOCUMENT, [false, true, true, false]),
            (Kinds::WINDOW, [false, false, true, false]),
            (Kinds::OTHER, [false, false, false, true]),
        ];
        let on = [Kinds::ELEMENT, Kinds::DOCUMENT, Kinds::WINDOW, Kinds::OTHER];
        for (fired_at, heard) in rows {
            let effect = Effect::at(fired_at, hears.clone());
            for (listener, expected) in on.iter().zip(heard) {
                assert_eq!(
                    effect.reaches(&Ear::on(*listener, hears.clone())),
                    expected,
                    "{fired_at:?} → {listener:?}"
                );
            }
        }
        // A host element's prop hears no navigation, no signal's `abort`,
        // no `print()`, no document's `readystatechange`; a click reaches it.
        let call = |obj: &str, field: &str| Expr::FieldAccess {
            obj: Box::new(Expr::Var(obj.into())),
            field: field.into(),
        };
        let host = Ear::host(Events::Any);
        let anywhere = Ear::on(Kinds::ALL, Events::Any);
        for (obj, method) in [
            ("history", "pushState"),
            ("location", "replace"),
            ("controller", "abort"),
            ("xhr", "send"),
            ("window", "print"),
            ("window", "open"),
            ("document", "write"),
        ] {
            let effect = fired_events(&call(obj, method), &[], &no_consts).unwrap();
            assert!(!effect.reaches(&host), "{obj}.{method}");
            assert!(effect.reaches(&anywhere), "{obj}.{method}");
        }
        let click = fired_events(&call("el", "click"), &[], &no_consts).unwrap();
        assert!(click.reaches(&Ear::host(Events::of_prop("onClick"))));
        // `onSelect` hears the document's `selectionchange`, and only it.
        let selection = Effect::at(Kinds::DOCUMENT, Events::of(&["selectionchange"]));
        assert!(selection.reaches(&Ear::host(Events::of_prop("onSelect"))));
        assert!(selection.reaches(&host));
        assert!(!selection.reaches(&Ear::host(Events::of_prop("onClick"))));
        // A `dispatchEvent` fires at its receiver.
        let ev = Expr::New {
            id: ExprId(1),
            fn_: Box::new(Expr::Var("Event".into())),
            args: vec![Expr::Lit(crate::ir::expr::Prim::String("ping".into()))],
            ctor: None,
            on_this: false,
        };
        let ping = Events::of(&["ping"]);
        let at_window = super::fired_events(
            &call("window", "dispatchEvent"),
            std::slice::from_ref(&ev),
            &no_consts,
            Root::Window,
            None,
        )
        .unwrap();
        assert!(!at_window.reaches(&Ear::host(ping.clone())));
        assert!(at_window.reaches(&Ear::on(Kinds::WINDOW, ping.clone())));
        let unknown = fired_events(&call("el", "dispatchEvent"), &[ev], &no_consts).unwrap();
        assert!(unknown.reaches(&Ear::host(ping)));
    }

    /// A method of a name runs only on a receiver of an interface with that
    /// method: the window's `open()` fires nothing in the document, a
    /// `Location`'s `replace()` navigates, a receiver the analysis does not
    /// know runs every interface's (#428).
    #[test]
    fn a_named_method_dispatches_on_the_receivers_of_its_interface() {
        let path = |names: &[&str]| {
            names
                .iter()
                .skip(1)
                .fold(Expr::Var(names[0].into()), |obj, f| Expr::FieldAccess {
                    obj: Box::new(obj),
                    field: (*f).into(),
                })
        };
        let free = |_: &str| true;
        let root = |names: &[&str]| Root::of_receiver(&path(names), &free);
        assert_eq!(root(&["window"]), Root::Window);
        assert_eq!(root(&["window", "document"]), Root::Document);
        assert_eq!(root(&["document", "location"]), Root::Location);
        assert_eq!(root(&["window", "history"]), Root::History);
        assert_eq!(root(&["navigation"]), Root::Navigation);
        assert_eq!(root(&["navigator", "clipboard"]), Root::Navigator);
        assert_eq!(root(&["router"]), Root::Bound);
        assert_eq!(
            Root::of_receiver(&path(&["location"]), &|n| n != "location"),
            Root::Bound,
            "a `location` the program binds"
        );
        let fires = |method: &str, at: Root| {
            let callee = Expr::FieldAccess {
                obj: Box::new(Expr::Var("x".into())),
                field: method.into(),
            };
            super::fired_events(&callee, &[], &no_consts, at, None)
        };
        let anywhere = Ear::on(Kinds::ALL, Events::Any);
        for (method, at) in [
            ("open", Root::Window),
            ("write", Root::Navigator),
            ("replace", Root::History),
            ("click", Root::Location),
            ("pushState", Root::Location),
            ("emit", Root::Window),
            ("dispatchEvent", Root::Location),
        ] {
            assert_eq!(fires(method, at), None, "{method} on {at:?}");
        }
        for (method, at) in [
            ("open", Root::Document),
            ("open", Root::Bound),
            ("replace", Root::Location),
            ("replace", Root::Bound),
            ("reload", Root::Navigation),
            ("pushState", Root::History),
            ("print", Root::Window),
            ("stop", Root::Window),
            ("click", Root::Bound),
            ("dispatchEvent", Root::Navigation),
        ] {
            assert!(
                fires(method, at).is_some_and(|e| e.reaches(&anywhere)),
                "{method} on {at:?}"
            );
        }
        // The document's `open()` fires at the document only.
        let open = fires("open", Root::Document).unwrap();
        assert!(!open.reaches(&Ear::on(Kinds::OTHER, Events::Any)));
    }

    #[test]
    fn react_props_hear_their_registered_events() {
        let click = Events::of(&["click"]);
        assert!(Events::of_prop("onClick").meets(&click));
        assert!(Events::of_prop("onClickCapture").meets(&click));
        // A checkbox's `onChange` runs on its click; no `onChange` runs on a
        // focus move.
        assert!(Events::of_prop("onChange").meets(&click));
        assert!(!Events::of_prop("onChange").meets(&Events::of(&["focusin", "focusout"])));
        assert!(!Events::of_prop("onMouseDown").meets(&click));
        assert!(Events::of_prop("onMouseDown").meets(&Events::of(&["mousedown"])));
        assert!(Events::of_prop("onDoubleClick").meets(&Events::of(&["dblclick"])));
        assert!(Events::of_prop("onFocus").meets(&Events::of(&["focusin"])));
        assert!(!Events::of_prop("onFocus").meets(&Events::of(&["focus"])));
        // A prop React does not register hears anything.
        assert!(Events::of_prop("onFrobnicate").meets(&Events::of(&["x"])));
    }

    #[test]
    fn a_click_fires_its_activation_events_a_focus_its_focus_events() {
        let call = |field: &str| Expr::FieldAccess {
            obj: Box::new(Expr::Var("el".into())),
            field: field.into(),
        };
        // #427: what the HTML Standard lets a click or a submission fire
        // before it returns; never a key, pointer, scroll or storage event.
        let click = fired_events(&call("click"), &[], &no_consts).unwrap();
        for heard in [
            "click",
            "input",
            "change",
            "submit",
            "formdata",
            "invalid",
            "reset",
            "command",
            "beforetoggle",
            "cancel",
            "navigate",
            "popstate",
            "focusin",
            "focusout",
        ] {
            assert!(click.meets(&Events::of_name(Some(heard))), "{heard}");
        }
        let submit = fired_events(&call("requestSubmit"), &[], &no_consts).unwrap();
        for heard in ["submit", "formdata", "invalid", "focusin"] {
            assert!(submit.meets(&Events::of_name(Some(heard))), "{heard}");
        }
        for unheard in [
            "keydown",
            "keyup",
            "resize",
            "scroll",
            "storage",
            "pointerdown",
            "mousedown",
            "mouseup",
            "toggle",
            "close",
            "hashchange",
        ] {
            let hears = Events::of_name(Some(unheard));
            assert!(!click.meets(&hears), "{unheard}");
            assert!(!submit.meets(&hears), "{unheard}");
        }
        assert!(!submit.meets(&Events::of_name(Some("click"))));
        assert!(click.meets(&Events::of_prop("onChange")));
        assert!(click.meets(&Events::of_prop("onSubmit")));
        assert!(!click.meets(&Events::of_prop("onKeyDown")));
        assert!(!click.meets(&Events::of_prop("onScroll")));
        // A dispatched `click` runs activation behaviour too; another named
        // event fires that name alone.
        let dispatched = |ctor: &str, name: &str| {
            let ev = Expr::New {
                id: ExprId(1),
                fn_: Box::new(Expr::Var(ctor.into())),
                args: vec![Expr::Lit(crate::ir::expr::Prim::String(name.into()))],
                ctor: None,
                on_this: false,
            };
            fired_events(&Expr::Var("dispatchEvent".into()), &[ev], &no_consts).unwrap()
        };
        assert!(dispatched("MouseEvent", "click").meets(&Events::of_name(Some("submit"))));
        assert_eq!(
            dispatched("Event", "ping"),
            Effect::at(Kinds::ALL, Events::of(&["ping"]))
        );
        let focus = fired_events(&call("focus"), &[], &no_consts).unwrap();
        assert!(focus.meets(&Events::of_prop("onFocus")));
        assert!(focus.meets(&Events::of_prop("onBlur")));
        // The blurred control's `change` reaches a native listener, never
        // React's `onChange`.
        assert!(!focus.meets(&Events::of_prop("onChange")));
        assert!(focus.meets(&Events::listening_to("change")));
        assert!(!focus.meets(&Events::of_prop("onClick")));
        assert_eq!(fired_events(&call("push"), &[], &no_consts), None);
    }

    #[test]
    fn a_listener_is_reached_by_the_dispatches_of_its_events_only() {
        let call = |field: &str| Expr::FieldAccess {
            obj: Box::new(Expr::Var("el".into())),
            field: field.into(),
        };
        let mut program = Dispatches::default();
        assert!(!program.reach(&Events::Any), "no dispatch");
        program.add(&fired_events(&call("focus"), &[], &no_consts).unwrap());
        assert!(!program.reach(&Events::of_name(Some("keydown"))));
        assert!(!program.reach(&Events::of_prop("onKeyDown")));
        assert!(program.reach(&Events::of_name(Some("focusin"))));
        assert!(program.reach(&Events::of_name(Some("change"))));
        assert!(program.reach(&Events::of_name(None)), "an unknown name");
        program.add(&Effect::at(Kinds::ELEMENT, Events::of(&["keydown"])));
        assert!(program.reach(&Events::of_prop("onKeyDown")));
        assert!(!program.reach(&Events::of_name(Some("resize"))));
        program.add(&fired_events(&call("click"), &[], &no_consts).unwrap());
        assert!(!program.reach(&Events::of_name(Some("resize"))), "#427");
        assert!(program.reach(&Events::of_name(Some("submit"))));
        program.add(&fired_events(&call("emit"), &[], &no_consts).unwrap());
        assert!(program.reach(&Events::of_name(Some("resize"))));
    }

    #[test]
    fn a_dom_method_fires_its_own_events_and_no_other() {
        // #428: each method fires what its steps fire before it returns.
        let call = |field: &str| Expr::FieldAccess {
            obj: Box::new(Expr::Var("x".into())),
            field: field.into(),
        };
        let fires = |method: &str, event: &str| {
            fired_events(&call(method), &[], &no_consts)
                .is_some_and(|f| f.meets(&Events::of_name(Some(event))))
        };
        for (method, event) in [
            ("reset", "reset"),
            ("submit", "formdata"),
            ("checkValidity", "invalid"),
            ("reportValidity", "invalid"),
            ("reportValidity", "focusin"),
            ("showPopover", "beforetoggle"),
            ("showModal", "focusin"),
            ("close", "close"),
            ("close", "beforetoggle"),
            ("requestClose", "cancel"),
            ("abort", "abort"),
            ("abort", "loadend"),
            ("open", "readystatechange"),
            ("send", "load"),
            ("print", "beforeprint"),
            ("pushState", "navigate"),
            ("replace", "popstate"),
            ("execCommand", "input"),
        ] {
            assert!(fires(method, event), "{method} {event}");
        }
        for (method, event) in [
            ("reset", "input"),
            ("submit", "submit"),
            ("close", "keydown"),
            ("abort", "click"),
            ("send", "message"),
            ("pushState", "popstate"),
            ("show", "toggle"),
        ] {
            assert!(!fires(method, event), "{method} {event}");
        }
        // Their events are queued: no dispatch.
        for method in [
            "select",
            "setSelectionRange",
            "play",
            "pause",
            "load",
            "remove",
        ] {
            assert_eq!(
                fired_events(&call(method), &[], &no_consts),
                None,
                "{method}"
            );
        }
        assert!(fired_events(&Expr::Var("print".into()), &[], &no_consts).is_some());
        assert!(
            fired_by_write("hash").is_some_and(|f| f.meets(&Events::of_name(Some("popstate"))))
        );
        assert!(fired_by_write("location").is_some());
        assert_eq!(fired_by_write("value"), None);
    }

    #[test]
    fn a_module_const_names_its_event() {
        let consts = |v: &str| (v == "KEYDOWN").then(|| "keydown".to_string());
        let name = Expr::Var("KEYDOWN".into());
        assert_eq!(
            Events::named(Some(&name), &consts),
            Events::of(&["keydown"])
        );
        assert_eq!(Events::named(Some(&name), &no_consts), Events::Any);
    }
}
