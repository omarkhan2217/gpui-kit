use crate::{A11yDisabledExt as _, TestSupportExt as _};
use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Div, Element, ElementId, FocusHandle, GlobalElementId,
    InspectorElementId, InteractiveElement, Interactivity, IntoElement, KeyDownEvent, LayoutId,
    ParentElement, Pixels, RenderOnce, Role, StatefulInteractiveElement, StyleRefinement, Styled,
    Window, div, prelude::FluentBuilder as _,
};
use smallvec::SmallVec;

use crate::StyledExt as _;

type ChangeHandler = Rc<dyn Fn(bool, &ClickEvent, &mut Window, &mut App)>;

/// An unstyled accordion root for application-owned items.
///
/// The root moves keyboard focus between the triggers that track a focus
/// handle:
///
/// - Down and Up move focus to the next and previous enabled trigger, wrapping
///   at both ends. Home and End move to the first and last enabled trigger.
/// - Moving focus requests no change: a trigger opens or closes its item only
///   when it is activated.
/// - Every trigger keeps its own place in the `Tab` order.
/// - Keys pressed in a panel stay with its content, and a nested accordion
///   moves between its own triggers only.
#[derive(IntoElement)]
pub struct Accordion {
    base: crate::ObservedElement<gpui::Stateful<Div>>,
    style: StyleRefinement,
    children: SmallVec<[AnyElement; 2]>,
}

impl Accordion {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id).test_support(),
            style: StyleRefinement::default(),
            children: SmallVec::new(),
        }
    }
}

impl Styled for Accordion {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Accordion {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl InteractiveElement for Accordion {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }

    fn track_focus(mut self, handle: &gpui::FocusHandle) -> Self {
        self.base = self.base.track_focus(handle);
        self
    }
}

impl StatefulInteractiveElement for Accordion {}

impl RenderOnce for Accordion {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let registry = TriggerRegistry::default();

        AccordionScope {
            registry: Some(registry.clone()),
            inner: self
                .base
                .role(Role::Group)
                .on_key_down(move |event, window, cx| {
                    handle_key_down(&registry.borrow(), event, window, cx)
                })
                .children(self.children)
                .refine_style(&self.style)
                .into_any_element(),
        }
    }
}

/// A trigger registered with its accordion during layout, in tree order.
struct TriggerEntry {
    focus_handle: FocusHandle,
    disabled: bool,
}

type TriggerRegistry = Rc<RefCell<Vec<TriggerEntry>>>;

thread_local! {
    static ACCORDION_STACK: RefCell<Vec<Option<TriggerRegistry>>> =
        const { RefCell::new(Vec::new()) };
}

/// Decides which accordion the triggers rendered while `inner` lays out join,
/// the same way [`crate::Tabs`] collects its tabs: the root publishes its own
/// registry, and a panel publishes none, because a trigger in its content is
/// not one of the accordion's headers.
struct AccordionScope {
    registry: Option<TriggerRegistry>,
    inner: AnyElement,
}

impl AccordionScope {
    fn current() -> Option<TriggerRegistry> {
        ACCORDION_STACK.with(|stack| stack.borrow().last().cloned().flatten())
    }
}

impl Element for AccordionScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        ACCORDION_STACK.with(|stack| stack.borrow_mut().push(self.registry.clone()));
        let layout_id = self.inner.request_layout(window, cx);
        ACCORDION_STACK.with(|stack| stack.borrow_mut().pop());
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(window, cx);
    }
}

fn handle_key_down(
    entries: &[TriggerEntry],
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if event.keystroke.modifiers.modified() {
        return;
    }
    // Focus in a panel, or on a control beside a trigger, is not on a header.
    let Some(current) = entries
        .iter()
        .position(|entry| entry.focus_handle.is_focused(window))
    else {
        return;
    };

    let enabled = |ix: &usize| !entries[*ix].disabled;
    let first = || (0..entries.len()).find(enabled);
    let last = || (0..entries.len()).rfind(enabled);
    let target = match event.keystroke.key.as_str() {
        "down" => (current + 1..entries.len()).find(enabled).or_else(first),
        "up" => (0..current).rfind(enabled).or_else(last),
        "home" => first(),
        "end" => last(),
        _ => return,
    };

    // A key that would leave focus where it is stays available to a parent.
    if let Some(target) = target.filter(|&target| target != current) {
        window.focus(&entries[target].focus_handle, cx);
        cx.stop_propagation();
    }
}

/// An unstyled accordion item connecting one trigger with its panel content.
#[derive(IntoElement)]
pub struct AccordionItem {
    base: Div,
    style: StyleRefinement,
    open: bool,
    disabled: bool,
    header: Option<AccordionHeader>,
    panel: Option<AccordionPanel>,
    children: SmallVec<[AnyElement; 2]>,
}

impl AccordionItem {
    pub fn new() -> Self {
        Self {
            base: div(),
            style: StyleRefinement::default(),
            open: false,
            disabled: false,
            header: None,
            panel: None,
            children: SmallVec::new(),
        }
    }
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn header(mut self, header: AccordionHeader) -> Self {
        self.header = Some(header);
        self
    }

    pub fn panel(mut self, panel: AccordionPanel) -> Self {
        self.panel = Some(panel);
        self
    }
}

impl Styled for AccordionItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for AccordionItem {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for AccordionItem {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base
            .when_some(self.header, |this, header| {
                this.child(header.open(self.open).disabled(self.disabled))
            })
            .when_some(self.panel, |this, panel| this.child(panel.open(self.open)))
            .children(self.children)
            .refine_style(&self.style)
    }
}

/// An unstyled heading that owns the trigger for one accordion item.
#[derive(IntoElement)]
pub struct AccordionHeader {
    id: Option<ElementId>,
    style: StyleRefinement,
    level: usize,
    trigger: AccordionTrigger,
    children: SmallVec<[AnyElement; 1]>,
}

impl AccordionHeader {
    pub fn new(trigger: AccordionTrigger) -> Self {
        Self {
            id: None,
            style: StyleRefinement::default(),
            level: 3,
            trigger,
            children: SmallVec::new(),
        }
    }
    pub fn level(mut self, level: usize) -> Self {
        self.level = level;
        self
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }
    fn open(mut self, open: bool) -> Self {
        self.trigger = self.trigger.open(open);
        self
    }

    fn disabled(mut self, disabled: bool) -> Self {
        self.trigger = self.trigger.disabled(disabled);
        self
    }
}

impl Styled for AccordionHeader {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for AccordionHeader {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for AccordionHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let content = div()
            .child(self.trigger)
            .children(self.children)
            .refine_style(&self.style);
        match self.id {
            Some(id) => content
                .id(id)
                .test_support()
                .role(Role::Heading)
                .aria_level(self.level)
                .into_any_element(),
            None => content.into_any_element(),
        }
    }
}

/// An unstyled accordion panel with controlled mounting.
#[derive(IntoElement)]
pub struct AccordionPanel {
    id: Option<ElementId>,
    style: StyleRefinement,
    open: bool,
    keep_mounted: bool,
    children: SmallVec<[AnyElement; 2]>,
}

impl AccordionPanel {
    pub fn new() -> Self {
        Self {
            id: None,
            style: StyleRefinement::default(),
            open: false,
            keep_mounted: false,
            children: SmallVec::new(),
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn keep_mounted(mut self, keep_mounted: bool) -> Self {
        self.keep_mounted = keep_mounted;
        self
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }
}

impl Styled for AccordionPanel {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for AccordionPanel {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for AccordionPanel {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        if !self.open && !self.keep_mounted {
            return gpui::Empty.into_any_element();
        }

        let content = div().children(self.children).refine_style(&self.style);
        AccordionScope {
            registry: None,
            inner: match self.id {
                Some(id) => content
                    .id(id)
                    .test_support()
                    .role(Role::Region)
                    .into_any_element(),
                None => content.into_any_element(),
            },
        }
        .into_any_element()
    }
}

/// An unstyled accordion trigger with controlled expanded state.
///
/// The application owns the title, disclosure icon, content, layout, and
/// animation. Activating the trigger requests the opposite of `open`.
#[derive(IntoElement)]
pub struct AccordionTrigger {
    base: crate::ObservedElement<gpui::Stateful<Div>>,
    style: StyleRefinement,
    children: SmallVec<[AnyElement; 2]>,
    open: bool,
    disabled: bool,
    focus_handle: Option<FocusHandle>,
    on_change: Option<ChangeHandler>,
}

impl AccordionTrigger {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id).test_support(),
            style: StyleRefinement::default(),
            children: SmallVec::new(),
            open: false,
            disabled: false,
            focus_handle: None,
            on_change: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Handles a requested change to the controlled expanded state.
    pub fn on_change(
        mut self,
        handler: impl Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl Styled for AccordionTrigger {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for AccordionTrigger {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl InteractiveElement for AccordionTrigger {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }

    fn track_focus(mut self, handle: &gpui::FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self.base = self.base.track_focus(handle);
        self
    }
}

impl StatefulInteractiveElement for AccordionTrigger {}

impl RenderOnce for AccordionTrigger {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let next_open = !self.open;
        if let Some((registry, focus_handle)) = AccordionScope::current().zip(self.focus_handle) {
            registry.borrow_mut().push(TriggerEntry {
                focus_handle,
                disabled: self.disabled,
            });
        }

        self.base
            .role(Role::Button)
            .aria_expanded(self.open)
            .when_some(
                (!self.disabled).then_some(self.on_change).flatten(),
                move |this, on_change| {
                    this.on_key_down(crate::actions::claim_enter)
                        .on_click(move |event, window, cx| on_change(next_open, event, window, cx))
                },
            )
            .children(self.children)
            .refine_style(&self.style)
            .a11y_disabled(self.disabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    use gpui::{
        Context, FocusHandle, Modifiers, Render, Role, VisualTestContext, accesskit, canvas, point,
        px,
    };

    #[gpui::test]
    fn trigger_projects_expanded_accessibility_state(cx: &mut gpui::TestAppContext) {
        let requested = Rc::new(RefCell::new(Vec::new()));
        let captured = Rc::new(RefCell::new(None));

        struct Probe {
            requested: Rc<RefCell<Vec<bool>>>,
            captured: Rc<RefCell<Option<accesskit::Node>>>,
        }

        impl Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let requested = self.requested.clone();
                let captured = self.captured.clone();
                canvas(
                    move |_, window, cx| {
                        let mut node = accesskit::Node::new(Role::Button);
                        AccordionTrigger::new("trigger")
                            .open(true)
                            .on_change(move |open, _, _, _| requested.borrow_mut().push(open))
                            .render(window, cx)
                            .into_element()
                            .write_a11y_info(&mut node);
                        *captured.borrow_mut() = Some(node);
                    },
                    |_, _, _, _| {},
                )
            }
        }

        let (_, window) = cx.add_window_view({
            let requested = requested.clone();
            let captured = captured.clone();
            move |_, _| Probe {
                requested,
                captured,
            }
        });
        window.update(|window, cx| window.draw(cx).clear(cx));

        let node = captured.borrow_mut().take().unwrap();
        assert_eq!(node.role(), Role::Button);
        assert_eq!(node.is_expanded(), Some(true));

        assert!(requested.borrow().is_empty());
    }

    struct TriggerHarness {
        open: bool,
        disabled: bool,
        requested: Rc<RefCell<Vec<bool>>>,
    }

    impl Render for TriggerHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let requested = self.requested.clone();
            AccordionTrigger::new("trigger")
                .open(self.open)
                .disabled(self.disabled)
                .size(px(100.))
                .on_change(move |open, _, _, _| requested.borrow_mut().push(open))
        }
    }

    fn harness(
        cx: &mut gpui::TestAppContext,
        open: bool,
        disabled: bool,
    ) -> (&mut VisualTestContext, Rc<RefCell<Vec<bool>>>) {
        let requested = Rc::new(RefCell::new(Vec::new()));
        let (_, cx) = cx.add_window_view({
            let requested = requested.clone();
            move |_, _| TriggerHarness {
                open,
                disabled,
                requested,
            }
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        (cx, requested)
    }

    #[gpui::test]
    fn pointer_requests_next_controlled_state_and_respects_disabled(cx: &mut gpui::TestAppContext) {
        let (cx, requested) = harness(cx, false, false);
        cx.simulate_click(point(px(10.), px(10.)), Modifiers::default());
        assert_eq!(&*requested.borrow(), &[true]);

        let (cx, requested) = harness(cx, true, true);
        cx.simulate_click(point(px(10.), px(10.)), Modifiers::default());
        assert!(requested.borrow().is_empty());
    }

    #[gpui::test]
    fn header_and_panel_project_structural_roles(cx: &mut gpui::TestAppContext) {
        let captured = Rc::new(RefCell::new(Vec::new()));

        struct Probe(Rc<RefCell<Vec<accesskit::Node>>>);

        impl Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let captured = self.0.clone();
                canvas(
                    move |_, window, cx| {
                        let mut header_node = accesskit::Node::new(Role::Heading);
                        AccordionHeader::new(AccordionTrigger::new("trigger"))
                            .id("header")
                            .level(2)
                            .render(window, cx)
                            .into_element()
                            .write_a11y_info(&mut header_node);

                        let mut panel_node = accesskit::Node::new(Role::Region);
                        AccordionPanel::new()
                            .id("panel")
                            .open(true)
                            .render(window, cx)
                            .into_element()
                            .write_a11y_info(&mut panel_node);
                        *captured.borrow_mut() = vec![header_node, panel_node];
                    },
                    |_, _, _, _| {},
                )
            }
        }

        let (_, view) = cx.add_window_view({
            let captured = captured.clone();
            move |_, _| Probe(captured)
        });
        view.update(|window, cx| window.draw(cx).clear(cx));
        let nodes = captured.borrow();
        assert_eq!(nodes[0].role(), Role::Heading);
        assert_eq!(nodes[1].role(), Role::Region);
    }

    struct DisabledProbe {
        nodes: std::rc::Rc<std::cell::RefCell<Vec<(bool, accesskit::Node)>>>,
    }

    impl gpui::Render for DisabledProbe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let nodes = self.nodes.clone();
            canvas(
                move |_, window, cx| {
                    let mut nodes = nodes.borrow_mut();
                    nodes.clear();
                    for disabled in [false, true] {
                        let mut node = accesskit::Node::new(Role::Button);
                        AccordionTrigger::new("trigger")
                            .disabled(disabled)
                            .render(window, cx)
                            .into_element()
                            .write_a11y_info(&mut node);
                        nodes.push((disabled, node));
                    }
                },
                |_, _, _, _| {},
            )
        }
    }

    #[gpui::test]
    fn a_disabled_trigger_marks_its_node_disabled(cx: &mut gpui::TestAppContext) {
        let nodes = std::rc::Rc::default();
        let (_, view) = cx.add_window_view({
            let nodes = std::rc::Rc::clone(&nodes);
            move |_, _| DisabledProbe { nodes }
        });
        view.update(|window, cx| window.draw(cx).clear(cx));

        let nodes = nodes.borrow();
        assert_eq!(nodes.len(), 2);
        for (disabled, node) in nodes.iter() {
            assert_eq!(node.is_disabled(), *disabled, "disabled {disabled}");
        }
    }

    /// An accordion of four headers. The third item is open: its panel holds a
    /// plain control and a trigger, and a nested accordion of two headers sits
    /// in the item itself. A trigger outside any accordion follows, and the
    /// parent records every key that reaches it.
    struct KeyboardHarness {
        disabled: Vec<usize>,
        headers: Vec<FocusHandle>,
        control: FocusHandle,
        loose: FocusHandle,
        nested: Vec<FocusHandle>,
        standalone: FocusHandle,
        requested: Rc<RefCell<Vec<bool>>>,
        passed: Rc<RefCell<Vec<String>>>,
    }

    impl KeyboardHarness {
        fn trigger(&self, id: &'static str, ix: usize, focus: &FocusHandle) -> AccordionTrigger {
            let requested = self.requested.clone();
            AccordionTrigger::new((id, ix))
                .track_focus(focus)
                .size(px(20.))
                .on_change(move |open, _, _, _| requested.borrow_mut().push(open))
        }
    }

    impl Render for KeyboardHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let passed = self.passed.clone();
            let nested = Accordion::new("nested").children(self.nested.iter().enumerate().map(
                |(ix, focus)| {
                    AccordionItem::new()
                        .header(AccordionHeader::new(self.trigger("nested", ix, focus)))
                },
            ));
            let panel = AccordionPanel::new()
                .child(div().id("control").size(px(20.)).track_focus(&self.control))
                .child(self.trigger("loose", 0, &self.loose));
            let mut content = Some((panel, nested));
            div()
                .on_key_down(move |event, _, _| {
                    passed.borrow_mut().push(event.keystroke.key.clone());
                })
                .child(
                    Accordion::new("accordion").children(self.headers.iter().enumerate().map(
                        |(ix, focus)| {
                            AccordionItem::new()
                                .open(ix == 2)
                                .disabled(self.disabled.contains(&ix))
                                .header(AccordionHeader::new(self.trigger("header", ix, focus)))
                                .when_some(content.take_if(|_| ix == 2), |this, (panel, nested)| {
                                    this.panel(panel).child(nested)
                                })
                        },
                    )),
                )
                .child(self.trigger("standalone", 0, &self.standalone))
        }
    }

    struct KeyboardFixture<'a> {
        cx: &'a mut VisualTestContext,
        view: gpui::Entity<KeyboardHarness>,
        requested: Rc<RefCell<Vec<bool>>>,
        passed: Rc<RefCell<Vec<String>>>,
    }

    impl KeyboardFixture<'_> {
        fn focus(&mut self, handle: impl FnOnce(&KeyboardHarness) -> FocusHandle) {
            let handle = self.view.read_with(self.cx, |this, _| handle(this));
            self.cx.update(|window, cx| {
                window.focus(&handle, cx);
                window.draw(cx).clear(cx);
            });
        }

        fn has_focus(&mut self, handle: impl FnOnce(&KeyboardHarness) -> FocusHandle) -> bool {
            let handle = self.view.read_with(self.cx, |this, _| handle(this));
            self.cx.update(|window, _| handle.is_focused(window))
        }

        /// The focused header of the outer accordion.
        fn header(&mut self) -> Option<usize> {
            let headers = self.view.read_with(self.cx, |this, _| this.headers.clone());
            self.cx
                .update(|window, _| headers.iter().position(|header| header.is_focused(window)))
        }

        /// The outer header that has focus after each of `keys`.
        fn walk(&mut self, keys: &str) -> Vec<Option<usize>> {
            keys.split(' ')
                .map(|key| {
                    self.cx.simulate_keystrokes(key);
                    self.cx.update(|window, cx| window.draw(cx).clear(cx));
                    self.header()
                })
                .collect()
        }

        /// The keys that reached the accordion's parent since the last call.
        fn passed(&mut self) -> Vec<String> {
            self.passed.take()
        }
    }

    fn keyboard_fixture<'a>(
        cx: &'a mut gpui::TestAppContext,
        disabled: &[usize],
    ) -> KeyboardFixture<'a> {
        let disabled = disabled.to_vec();
        let requested: Rc<RefCell<Vec<bool>>> = Rc::default();
        let passed: Rc<RefCell<Vec<String>>> = Rc::default();
        let (view, cx) = cx.add_window_view({
            let (requested, passed) = (requested.clone(), passed.clone());
            move |_, cx| KeyboardHarness {
                disabled,
                headers: (0..4).map(|_| cx.focus_handle()).collect(),
                control: cx.focus_handle(),
                loose: cx.focus_handle(),
                nested: (0..2).map(|_| cx.focus_handle()).collect(),
                standalone: cx.focus_handle(),
                requested,
                passed,
            }
        });
        KeyboardFixture {
            cx,
            view,
            requested,
            passed,
        }
    }

    #[gpui::test]
    fn arrows_move_between_enabled_headers_and_wrap(cx: &mut gpui::TestAppContext) {
        let mut f = keyboard_fixture(cx, &[1]);
        f.focus(|this| this.headers[0].clone());
        assert_eq!(f.walk("down down down"), [Some(2), Some(3), Some(0)]);
        assert_eq!(f.walk("up up up"), [Some(3), Some(2), Some(0)]);
        assert!(f.requested.borrow().is_empty(), "moving toggles nothing");
        assert!(f.passed().is_empty(), "the accordion used every key");
    }

    #[gpui::test]
    fn home_and_end_reach_the_outer_enabled_headers(cx: &mut gpui::TestAppContext) {
        let mut f = keyboard_fixture(cx, &[0]);
        f.focus(|this| this.headers[2].clone());
        assert_eq!(f.walk("home end"), [Some(1), Some(3)]);

        let mut f = keyboard_fixture(f.cx, &[3]);
        f.focus(|this| this.headers[1].clone());
        assert_eq!(f.walk("end home"), [Some(2), Some(0)]);
        assert!(f.requested.borrow().is_empty(), "moving toggles nothing");
    }

    #[gpui::test]
    fn a_header_disabled_while_focused_still_leads_to_its_neighbors(cx: &mut gpui::TestAppContext) {
        let mut f = keyboard_fixture(cx, &[1]);
        f.focus(|this| this.headers[1].clone());
        assert_eq!(f.walk("down"), [Some(2)]);
        f.focus(|this| this.headers[1].clone());
        assert_eq!(f.walk("up"), [Some(0)]);
    }

    #[gpui::test]
    fn modified_keys_are_left_to_the_parent(cx: &mut gpui::TestAppContext) {
        let mut f = keyboard_fixture(cx, &[]);
        f.focus(|this| this.headers[1].clone());
        for (modifier, key) in [
            ("shift", "down"),
            ("ctrl", "up"),
            ("alt", "end"),
            ("cmd", "home"),
        ] {
            assert_eq!(f.walk(&format!("{modifier}-{key}")), [Some(1)]);
            assert_eq!(f.passed(), [key], "{modifier}-{key} reaches the parent");
        }
        assert_eq!(f.walk("down"), [Some(2)], "the plain key still moves");
    }

    #[gpui::test]
    fn a_key_that_moves_no_focus_reaches_the_parent(cx: &mut gpui::TestAppContext) {
        let mut f = keyboard_fixture(cx, &[1, 2, 3]);
        f.focus(|this| this.headers[0].clone());
        for key in ["down", "up", "home", "end"] {
            assert_eq!(f.walk(key), [Some(0)]);
            assert_eq!(f.passed(), [key], "{key} has nowhere to go");
        }

        let mut f = keyboard_fixture(f.cx, &[]);
        f.focus(|this| this.headers[0].clone());
        assert_eq!(f.walk("home"), [Some(0)]);
        assert_eq!(f.passed(), ["home"]);
        assert_eq!(f.walk("end"), [Some(3)]);
        assert!(f.passed().is_empty());
    }

    #[gpui::test]
    fn keys_pressed_in_a_panel_do_not_move_between_headers(cx: &mut gpui::TestAppContext) {
        let mut f = keyboard_fixture(cx, &[]);
        for key in ["down", "up", "home", "end"] {
            f.focus(|this| this.control.clone());
            f.walk(key);
            assert!(f.has_focus(|this| this.control.clone()), "{key}");
            assert_eq!(f.passed(), [key]);

            // A trigger in the panel is content, not one of the headers.
            f.focus(|this| this.loose.clone());
            f.walk(key);
            assert!(f.has_focus(|this| this.loose.clone()), "{key}");
            assert_eq!(f.passed(), [key]);
        }

        f.focus(|this| this.headers[2].clone());
        assert_eq!(f.walk("down"), [Some(3)], "the panel's own header moves");
    }

    #[gpui::test]
    fn nested_accordions_move_within_their_own_level(cx: &mut gpui::TestAppContext) {
        let mut f = keyboard_fixture(cx, &[]);
        f.focus(|this| this.nested[0].clone());
        for (key, ix) in [("down", 1), ("down", 0), ("up", 1), ("home", 0), ("end", 1)] {
            f.walk(key);
            assert!(f.has_focus(|this| this.nested[ix].clone()), "{key}");
        }
        assert!(f.passed().is_empty());

        // The nested headers do not come between their item and the next.
        f.focus(|this| this.headers[2].clone());
        assert_eq!(f.walk("down up"), [Some(3), Some(2)]);
    }

    #[gpui::test]
    fn a_trigger_outside_an_accordion_leaves_the_keys_alone(cx: &mut gpui::TestAppContext) {
        let mut f = keyboard_fixture(cx, &[]);
        for key in ["down", "up", "home", "end"] {
            f.focus(|this| this.standalone.clone());
            f.walk(key);
            assert!(f.has_focus(|this| this.standalone.clone()), "{key}");
            assert_eq!(f.passed(), [key]);
        }

        f.focus(|this| this.headers[0].clone());
        assert_eq!(f.walk("up"), [Some(3)], "it is not one of the headers");
    }
}
