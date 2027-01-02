use std::{ops::Range, rc::Rc};

use gpui::{
    A11ySubtreeBuilder, AccessibleAction, Along, AnyElement, App, AppContext, Axis, Bounds,
    Context, Element, ElementId, Empty, Entity, EventEmitter, GlobalElementId, Hitbox,
    InspectorElementId, InteractiveElement, Interactivity, IntoElement, IsZero as _, KeyDownEvent,
    Keystroke, LayoutId, MouseMoveEvent, MouseUpEvent, Orientation, ParentElement, Pixels,
    Position, Render, RenderOnce, Role, Size, StatefulInteractiveElement, Style, StyleRefinement,
    Styled, Window,
    accesskit::{ActionData, Node},
    div,
    prelude::FluentBuilder,
    px, relative, size,
};

use crate::{AxisExt, StyledExt as _, TestSupportExt as _, h_flex, v_flex};

use super::{PANEL_MIN_SIZE, ResizableState, ResizeHandleRenderer, resizable_panel, resize_handle};

/// How far an arrow key moves a handle.
const KEY_STEP: Pixels = px(10.);

/// How far a key moves a handle: an arrow along its axis one [`KEY_STEP`],
/// Home and End as far as the panels let it. `None` for any other key and for
/// a key held with a modifier.
///
/// The arrows are physical, as a drag is: a group lays its panels out from the
/// left in a right-to-left interface too.
fn key_delta(keystroke: &Keystroke, axis: Axis) -> Option<Pixels> {
    if keystroke.modifiers.modified() {
        return None;
    }
    match (keystroke.key.as_str(), axis) {
        ("left", Axis::Horizontal) | ("up", Axis::Vertical) => Some(-KEY_STEP),
        ("right", Axis::Horizontal) | ("down", Axis::Vertical) => Some(KEY_STEP),
        ("home", _) => Some(-Pixels::MAX),
        ("end", _) => Some(Pixels::MAX),
        _ => None,
    }
}

type OnResize = Rc<dyn Fn(&Entity<ResizableState>, &mut Window, &mut App)>;

/// What the parts of one group act on. Every divider has several listeners on
/// every frame; they share this rather than hold an entity each, which is counted
/// behind a lock.
struct SharedGroup {
    state: Entity<ResizableState>,
    on_resize: OnResize,
}

impl SharedGroup {
    /// Move the divider after the panel at `ix` by `delta`, as one gesture.
    fn move_handle(&self, ix: usize, delta: Pixels, window: &mut Window, cx: &mut App) {
        let moved = self
            .state
            .update(cx, |state, cx| state.move_handle(ix, delta, window, cx));
        if moved {
            (self.on_resize)(&self.state, window, cx);
        }
    }
}

pub enum ResizablePanelEvent {
    Resized,
}

#[derive(Clone)]
pub(crate) struct DragPanel;
impl Render for DragPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
        Empty
    }
}

/// A group of resizable panels.
#[derive(IntoElement)]
pub struct ResizablePanelGroup {
    id: ElementId,
    state: Option<Entity<ResizableState>>,
    axis: Axis,
    size: Option<Pixels>,
    children: Vec<ResizablePanel>,
    on_resize: OnResize,
    handle_appearance: Option<ResizeHandleRenderer>,
}

impl ResizablePanelGroup {
    /// Create a new resizable panel group.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            axis: Axis::Horizontal,
            children: vec![],
            state: None,
            size: None,
            on_resize: Rc::new(|_, _, _| {}),
            handle_appearance: None,
        }
    }

    /// Hand the painted part of every divider in this group to `appearance`.
    ///
    /// The hit area, the cursor and the drag stay here; a renderer that
    /// returns `None` for a given handle leaves the built-in line on it.
    pub fn with_handle_appearance(mut self, appearance: ResizeHandleRenderer) -> Self {
        self.handle_appearance = Some(appearance);
        self
    }

    /// Bind yourself to a resizable state entity.
    ///
    /// If not provided, it will handle its own state internally.
    pub fn with_state(mut self, state: &Entity<ResizableState>) -> Self {
        self.state = Some(state.clone());
        self
    }

    /// Set the axis of the resizable panel group, default is horizontal.
    pub fn axis(mut self, axis: Axis) -> Self {
        self.axis = axis;
        self
    }

    /// Add a panel to the group.
    ///
    /// - The `axis` will be set to the same axis as the group.
    /// - The `initial_size` will be set to the average size of all panels if not provided.
    /// - The `group` will be set to the group entity.
    pub fn child(mut self, panel: impl Into<ResizablePanel>) -> Self {
        self.children.push(panel.into());
        self
    }

    /// Add multiple panels to the group.
    pub fn children<I>(mut self, panels: impl IntoIterator<Item = I>) -> Self
    where
        I: Into<ResizablePanel>,
    {
        self.children
            .extend(panels.into_iter().map(|panel| panel.into()));
        self
    }

    /// Set size of the resizable panel group
    ///
    /// - When the axis is horizontal, the size is the height of the group.
    /// - When the axis is vertical, the size is the width of the group.
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = Some(size);
        self
    }

    /// Set the callback to be called when the panels are resized.
    ///
    /// ## Callback arguments
    ///
    /// - Entity<ResizableState>: The state of the ResizablePanelGroup.
    pub fn on_resize(
        mut self,
        on_resize: impl Fn(&Entity<ResizableState>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_resize = Rc::new(on_resize);
        self
    }
}

impl<T> From<T> for ResizablePanel
where
    T: Into<AnyElement>,
{
    fn from(value: T) -> Self {
        resizable_panel().child(value.into())
    }
}

impl From<ResizablePanelGroup> for ResizablePanel {
    fn from(value: ResizablePanelGroup) -> Self {
        resizable_panel().child(value)
    }
}

impl EventEmitter<ResizablePanelEvent> for ResizablePanelGroup {}

impl RenderOnce for ResizablePanelGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.state.unwrap_or(
            window.use_keyed_state(self.id.clone(), cx, |_, _| ResizableState::default()),
        );
        let container = if self.axis.is_horizontal() {
            h_flex()
        } else {
            v_flex()
        };

        // Sync panels to the state
        let panels_count = self.children.len();
        state.update(cx, |state, cx| {
            state.sync_panels_count(self.axis, panels_count, cx);
            state.adopt_initial_sizes(&self.children);
            state.sync_panel_visibility(self.children.iter().map(|panel| panel.visible), cx);
        });

        let group = Rc::new(SharedGroup {
            state,
            on_resize: self.on_resize,
        });

        container
            .id(self.id)
            .size_full()
            // The group only distributes space along its own axis, so a caller
            // supplied size can only mean the cross axis.
            .when_some(self.size, |this, size| match self.axis {
                Axis::Horizontal => this.h(size),
                Axis::Vertical => this.w(size),
            })
            .children(
                self.children
                    .into_iter()
                    .enumerate()
                    .map(|(ix, mut panel)| {
                        panel.panel_ix = ix;
                        panel.axis = self.axis;
                        panel.group = Some(group.clone());
                        panel.handle_appearance = self.handle_appearance.clone();
                        panel
                    }),
            )
            .child(ResizePanelGroupElement {
                group,
                axis: self.axis,
            })
    }
}

/// A resizable panel inside a [`ResizablePanelGroup`].
///
/// Implements [`Styled`], so call sites can override the panel's
/// rendered styles. User overrides are applied **between** the panel's
/// flex defaults and its size management — the caller can override the
/// internal `flex_grow: 1` (e.g. via `.flex_none()`) and add their own
/// padding / colors / borders, while the panel's runtime size
/// constraints (`min_w`/`max_w`/`flex_basis` driven by `ResizableState`)
/// always win.
///
/// A common override is `.flex_none()`: the panel sets `flex_grow: 1`
/// internally, so a sized panel that should hold its width when a
/// sibling collapses needs to opt out of growth via `.flex_none()`.
///
/// To keep a panel's size when the group's container resizes, use
/// [`ResizablePanel::fixed`].
///
/// ```ignore
/// h_resizable("layout")
///     .child(resizable_panel().size(px(220.)).flex_none().child(sidebar))
///     .child(resizable_panel().child(content))                // flex
///     .child(resizable_panel().size(px(280.)).flex_none().child(metadata))
/// ```
///
/// **Reserved styles**: do not call these from outside — they fight the
/// panel's own layout management:
/// - `.flex_basis(...)` — driven by `ResizableState`, not by the caller.
/// - `.absolute()` — would remove the panel from the resizable's flex flow.
/// - `.overflow_hidden()` — may clip the resize handle, which is positioned
///   absolute at `left: -4px` of each panel after the first.
#[derive(IntoElement)]
pub struct ResizablePanel {
    axis: Axis,
    panel_ix: usize,
    group: Option<Rc<SharedGroup>>,
    /// Initial size is the size that the panel has when it is created.
    pub(super) initial_size: Option<Pixels>,
    /// size range limit of this panel.
    pub(super) size_range: Range<Pixels>,
    children: Vec<AnyElement>,
    pub(super) visible: bool,
    style: StyleRefinement,
    handle_appearance: Option<ResizeHandleRenderer>,
    fixed: bool,
}

impl ResizablePanel {
    /// Create a new resizable panel.
    pub(super) fn new() -> Self {
        Self {
            panel_ix: 0,
            initial_size: None,
            group: None,
            size_range: (PANEL_MIN_SIZE..Pixels::MAX),
            axis: Axis::Horizontal,
            children: vec![],
            visible: true,
            style: StyleRefinement::default(),
            handle_appearance: None,
            fixed: false,
        }
    }

    /// Set the visibility of the panel, default is true.
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Set the initial size of the panel.
    pub fn size(mut self, size: impl Into<Pixels>) -> Self {
        self.initial_size = Some(size.into());
        self
    }

    /// Set the size range to limit panel resize.
    ///
    /// Default is [`PANEL_MIN_SIZE`] to [`Pixels::MAX`].
    pub fn size_range(mut self, range: impl Into<Range<Pixels>>) -> Self {
        self.size_range = range.into();
        self
    }

    /// Keep this panel's size when the group's container resizes.
    ///
    /// When the container grows or shrinks, the other panels share the
    /// difference in proportion to their sizes, so a sidebar or an inspector
    /// keeps the width the user gave it. Dragging its own handle still resizes
    /// it. It needs a [`Self::size`], and at least one panel in the group
    /// should not be fixed.
    pub fn fixed(mut self) -> Self {
        self.fixed = true;
        self
    }
}

impl Styled for ResizablePanel {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for ResizablePanel {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ResizablePanel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if !self.visible {
            return div().id(("resizable-panel", self.panel_ix));
        }

        let group = self
            .group
            .expect("BUG: The `group` in ResizablePanel should be present.");
        let state = &group.state;
        let previous_panel = state.read(cx).previous_visible_panel(self.panel_ix);

        // The divider before this panel, if the focus can be on it, and whether it
        // is. There is nothing to do on a divider that cannot move, so that one is
        // no Tab stop.
        let divider = previous_panel.and_then(|ix| {
            let current = state.read(cx);
            let can_move = current.can_move_handle(ix);
            let tab_stop = current.handle_focus(ix).map(|focus| focus.tab_stop);
            if tab_stop.unwrap_or(false) != can_move {
                state.update(cx, |state, cx| state.set_handle_tab_stop(ix, can_move, cx));
            }
            let focused = state.read(cx).handle_focus(ix)?.is_focused(window);
            (can_move || focused).then_some((ix, focused))
        });
        let focused_divider = divider.and_then(|(ix, focused)| focused.then_some(ix));
        let focus_visible = focused_divider.is_some() && window.last_input_was_keyboard();

        // The element that measures the panel holds the focus of its divider, so
        // the keys arrive here. Keys from its contents are not the divider's.
        let keys = focused_divider.map(|ix| {
            let (axis, group) = (self.axis, group.clone());
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                let focused = group
                    .state
                    .read(cx)
                    .handle_focus(ix)
                    .is_some_and(|focus| focus.is_focused(window));
                if focused && let Some(delta) = key_delta(&event.keystroke, axis) {
                    group.move_handle(ix, delta, window, cx);
                    cx.stop_propagation();
                }
            }
        });
        // Only assistive technology reads the rest. On other frames a divider is
        // only somewhere the focus can go.
        let splitter = divider
            .filter(|_| window.is_a11y_active())
            .map(|(ix, focused)| Splitter {
                ix,
                axis: self.axis,
                scale_factor: window.scale_factor(),
                focused,
                value: None,
            });
        // A fixed panel needs a size to keep; without one it lays out as usual.
        let fixed = self.fixed && self.initial_size.is_some();
        let measure = PanelMeasure {
            group: group.clone(),
            panel_ix: self.panel_ix,
            size_range: self.size_range.clone(),
            fixed,
            divider: previous_panel,
            focusable: divider.is_some(),
            splitter,
            interactivity: None,
        };
        let measure = if measure.splitter.is_some() {
            let measure = measure.test_support();
            // The element binds the focus as it paints. A snapshot asks for it
            // on the element.
            #[cfg(feature = "test-support")]
            let measure = measure.when_some(
                divider.and_then(|(ix, _)| state.read(cx).handle_focus(ix)),
                |this, focus| this.track_focus(focus),
            );
            measure.into_any_element()
        } else {
            measure.into_any_element()
        };

        let panel_state = state
            .read(cx)
            .panels
            .get(self.panel_ix)
            .expect("BUG: The `index` of ResizablePanel should be one of in `state`.");
        let size_range = self.size_range.clone();

        div()
            .id(("resizable-panel", self.panel_ix))
            .flex()
            .flex_grow_1()
            .size_full()
            .relative()
            // Apply caller style overrides here — between the flex defaults
            // above and the size management below. This lets callers cancel
            // the unconditional `.flex_grow_1()` (via `.flex_none()`, the load-
            // bearing case for sized panels next to a collapsing sibling) and
            // add their own padding / colors / borders, while keeping the
            // panel's runtime size constraints (min/max + `flex_basis` driven
            // by `ResizableState`) authoritative.
            .refine_style(&self.style)
            .when_some(keys, |this, keys| this.on_key_down(keys))
            .when(self.axis.is_vertical(), |this| {
                this.min_h(size_range.start).max_h(size_range.end)
            })
            .when(self.axis.is_horizontal(), |this| {
                this.min_w(size_range.start).max_w(size_range.end)
            })
            // 1. initial_size is None, to use auto size.
            // 2. initial_size is Some and size is none, to use the initial size of the panel for first time render.
            // 3. initial_size is Some and size is Some, use `size`.
            .when(self.initial_size.is_none(), |this| this.flex_shrink_1())
            .when_some(self.initial_size, |this, initial_size| {
                // The `self.size` is None, that mean the initial size for the panel,
                // so we need set `flex_shrink_0` To let it keep the initial size.
                this.when(
                    panel_state.size.is_none() && !initial_size.is_zero(),
                    |this| this.flex_none(),
                )
                .flex_basis(initial_size)
            })
            .map(|this| match panel_state.layout_size() {
                Some(size) => this.flex_basis(size.min(size_range.end).max(size_range.start)),
                None => this,
            })
            // A fixed panel neither grows nor shrinks with the container, so
            // the first frame of a resize already has its size. Not
            // `flex_none`, which also resets the basis set above.
            .when(fixed, |this| this.flex_grow_0().flex_shrink_0())
            // Ahead of the contents, so that Tab and assistive technology meet the
            // divider in the order on the screen. The band itself has to paint
            // over those contents and so comes after them.
            .child(measure)
            .children(self.children)
            .when_some(previous_panel, |this, ix| {
                let axis = self.axis;
                let group = group.clone();
                this.child(
                    resize_handle(("resizable-handle", ix), self.axis)
                        .focus_visible(focus_visible)
                        .when_some(self.handle_appearance.clone(), |handle, appearance| {
                            handle.with_appearance(appearance)
                        })
                        .on_drag(DragPanel, move |drag_panel, _, window, cx| {
                            cx.stop_propagation();
                            group.state.update(cx, |state, cx| {
                                state.resizing_panel_ix = Some(ix);
                                let Some(panel) = state.panels.get(ix) else {
                                    return;
                                };
                                let pointer = window.mouse_position();
                                let requested_size = match axis {
                                    Axis::Horizontal => pointer.x - panel.bounds.left(),
                                    Axis::Vertical => pointer.y - panel.bounds.top(),
                                };
                                state.resize_panel_at_handle(ix, requested_size, window, cx);
                            });
                            cx.new(|_| drag_panel.clone())
                        }),
                )
            })
    }
}

/// Lays an element over its whole parent, out of the flow.
fn overlay_style() -> Style {
    let mut style = Style::default();
    style.position = Position::Absolute;
    style.inset.top = px(0.).into();
    style.inset.left = px(0.).into();
    style.size = size(relative(1.).into(), relative(1.).into());
    style
}

/// What assistive technology is told about a divider.
struct Splitter {
    /// The panel before the divider.
    ix: usize,
    axis: Axis,
    scale_factor: f32,
    focused: bool,
    /// Where the divider is and the range it can move in, once this frame has
    /// laid out the panels up to it.
    value: Option<(Pixels, Range<Pixels>)>,
}

impl Splitter {
    fn write_value(&self, node: &mut Node) {
        if let Some((position, range)) = &self.value {
            node.set_numeric_value(position.as_f32() as f64);
            node.set_min_numeric_value(range.start.as_f32() as f64);
            node.set_max_numeric_value(range.end.as_f32() as f64);
        }
    }
}

/// Measures a panel, and stands for the divider before it: it holds the focus of
/// the divider and, while assistive technology is connected, is its splitter.
struct PanelMeasure {
    group: Rc<SharedGroup>,
    panel_ix: usize,
    size_range: Range<Pixels>,
    fixed: bool,
    /// The panel before the divider.
    divider: Option<usize>,
    /// Whether the divider can take the focus.
    focusable: bool,
    splitter: Option<Splitter>,
    /// Built when it is used. It is a kilobyte, and the element is moved several
    /// times before that.
    interactivity: Option<Box<Interactivity>>,
}

/// Binds listeners to an [`Interactivity`] in place.
struct Bind<'a>(&'a mut Interactivity);

impl InteractiveElement for Bind<'_> {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.0
    }
}

impl StatefulInteractiveElement for Bind<'_> {}

/// Let assistive technology focus and move the divider after the panel at `ix`.
fn bind_splitter_actions(interactivity: &mut Interactivity, group: &Rc<SharedGroup>, ix: usize) {
    Bind(interactivity)
        .on_a11y_action(AccessibleAction::Focus, {
            let group = group.clone();
            move |_, window, cx| {
                if let Some(focus) = group.state.read(cx).handle_focus(ix).cloned() {
                    window.focus(&focus, cx);
                }
            }
        })
        .on_a11y_action(AccessibleAction::Increment, {
            let group = group.clone();
            move |_, window, cx| group.move_handle(ix, KEY_STEP, window, cx)
        })
        .on_a11y_action(AccessibleAction::Decrement, {
            let group = group.clone();
            move |_, window, cx| group.move_handle(ix, -KEY_STEP, window, cx)
        })
        .on_a11y_action(AccessibleAction::SetValue, {
            let group = group.clone();
            move |data, window, cx| {
                if let Some(ActionData::NumericValue(target)) = data
                    && target.is_finite()
                {
                    let (position, _) = group.state.read(cx).handle_position(ix);
                    group.move_handle(ix, px(*target as f32) - position, window, cx);
                }
            }
        });
}

impl InteractiveElement for PanelMeasure {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.interactivity.get_or_insert_default()
    }
}

impl StatefulInteractiveElement for PanelMeasure {}

impl Element for PanelMeasure {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    /// Only a splitter uses it, but the element has it all the time. Layout finds
    /// the elements of the last frame by their order below an ID, so one that came
    /// and went would lay out the contents of the panel again.
    fn id(&self) -> Option<ElementId> {
        Some(("resizable-handle-focus", self.divider?).into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (window.request_layout(overlay_style(), None, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let state = &self.group.state;
        if let Some(focus) = self
            .divider
            .filter(|_| self.focusable)
            .and_then(|divider| state.read(cx).handle_focus(divider))
        {
            if self.splitter.as_ref().is_some_and(|it| it.focused) {
                // Reports the focus to assistive technology, which only the one
                // divider that has it needs. Nothing is hit here: a press on the
                // divider belongs to its band.
                let nowhere = Bounds::new(bounds.origin, Size::default());
                let focus = focus.clone();
                let interactivity = self.interactivity.get_or_insert_default();
                Bind(interactivity).track_focus(&focus);
                interactivity.prepaint(
                    id,
                    None,
                    nowhere,
                    nowhere.size,
                    window,
                    cx,
                    |_, _, _, _, _| {},
                );
            } else {
                window.set_focus_handle(focus, cx);
            }
        }

        let ix = self.panel_ix;
        if state
            .read(cx)
            .panel_size_changes(ix, bounds, &self.size_range, self.fixed)
        {
            let moved_panel = window.is_a11y_active().then_some(ix);
            state.update(cx, |state, cx| {
                state.update_panel_size(ix, bounds, self.size_range.clone(), self.fixed, cx);
                state.moved_panel = moved_panel;
            });
        }

        // The panels up to this one are laid out by now, so this frame can tell
        // where its divider is, not where the last one was.
        let current = state.read(cx);
        let value = self
            .splitter
            .as_ref()
            .map(|splitter| current.handle_position(splitter.ix));
        if current.panels[ix].told != value {
            let told = value.clone();
            state.update(cx, |state, _| state.panels[ix].told = told);
        }
        if let Some(splitter) = &mut self.splitter {
            splitter.value = value;
        }
        None
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(divider) = self.divider.filter(|_| self.focusable) else {
            return;
        };
        let mut interactivity = self.interactivity.take().unwrap_or_default();
        if let Some(focus) = self.group.state.read(cx).handle_focus(divider) {
            Bind(&mut interactivity).track_focus(focus);
        }
        if self.splitter.is_some() {
            bind_splitter_actions(&mut interactivity, &self.group, divider);
        }
        // A focus alone keeps no state between frames.
        let id = id.filter(|_| self.splitter.is_some());
        interactivity.paint(id, None, bounds, None, window, cx, |_, _, _| {});
    }

    fn a11y_role(&self) -> Option<Role> {
        self.splitter.as_ref().map(|_| Role::Splitter)
    }

    fn write_a11y_info(&self, node: &mut Node) {
        let Some(splitter) = &self.splitter else {
            return;
        };
        // The divider is the edge of the panel that this element fills.
        if let Some(mut bounds) = node.bounds() {
            let line = splitter.scale_factor as f64;
            match splitter.axis {
                Axis::Horizontal => bounds.x1 = bounds.x0 + line,
                Axis::Vertical => bounds.y1 = bounds.y0 + line,
            }
            node.set_bounds(bounds);
        }
        // The orientation of the line, not of its movement.
        node.set_orientation(match splitter.axis {
            Axis::Horizontal => Orientation::Vertical,
            Axis::Vertical => Orientation::Horizontal,
        });
        splitter.write_value(node);
        node.set_numeric_value_step(KEY_STEP.as_f32() as f64);
        for action in [
            AccessibleAction::Focus,
            AccessibleAction::Increment,
            AccessibleAction::Decrement,
            AccessibleAction::SetValue,
        ] {
            node.add_action(action);
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        _: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        if let Some(splitter) = &self.splitter {
            splitter.write_value(builder.parent_node());
        }
    }
}

struct ResizePanelGroupElement {
    group: Rc<SharedGroup>,
    axis: Axis,
}

impl Element for ResizePanelGroupElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (window.request_layout(overlay_style(), None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // A divider was told to assistive technology before the panels after it
        // were laid out. Where that left its range behind, one more frame corrects
        // it. A notify during a draw schedules none, so it waits for the draw.
        if let Some(moved) = self.group.state.read(cx).moved_panel {
            let behind = self.group.state.update(cx, |state, _| {
                state.moved_panel = None;
                state.splitters_are_behind(moved, window)
            });
            if behind {
                let state = self.group.state.clone();
                window.defer(cx, move |_, cx| state.update(cx, |_, cx| cx.notify()));
            }
        }

        // The same bounds as last frame change nothing; updating the state for
        // them would mark it changed every frame.
        if self.group.state.read(cx).bounds == bounds {
            return;
        }
        self.group.state.update(cx, |state, cx| {
            let size_changed = state.bounds.size.along(self.axis) != bounds.size.along(self.axis);

            state.bounds = bounds;

            if size_changed {
                state.adjust_to_container_size(cx);
                // The adjustment lands after this frame's layout has already been
                // computed, and a notify raised during a draw only records the view
                // as dirty without scheduling a frame for it. Defer the notify so it
                // runs once the draw has finished and can schedule the settling
                // frame. Otherwise that frame stays pending until some later input
                // repaints the window, and the divider appears to jump on hover.
                let state = cx.entity();
                window.defer(cx, move |_, cx| {
                    state.update(cx, |_, cx| cx.notify());
                });
            }
        })
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // A drag cancelled with `cx.stop_active_drag` gets no mouse up, so end
        // it after this frame instead of leaving `is_resizing()` stuck.
        if self.group.state.read(cx).resizing_panel_ix.is_some() && !cx.has_active_drag() {
            let group = self.group.clone();
            window.defer(cx, move |window, cx| {
                if group.state.read(cx).resizing_panel_ix.is_none() || cx.has_active_drag() {
                    return;
                }
                group.state.update(cx, |state, cx| {
                    state.done_resizing(cx);
                    cx.notify();
                });
                (group.on_resize)(&group.state, window, cx);
            });
        }

        window.on_mouse_event({
            let group = self.group.clone();
            let axis = self.axis;
            move |e: &MouseMoveEvent, phase, window, cx| {
                if !phase.bubble() || !cx.has_active_drag() {
                    return;
                }
                let Some(ix) = group.state.read(cx).resizing_panel_ix else {
                    return;
                };

                group.state.update(cx, |state, cx| {
                    let Some(panel) = state.panels.get(ix) else {
                        return;
                    };

                    match axis {
                        Axis::Horizontal => state.resize_panel_at_handle(
                            ix,
                            e.position.x - panel.bounds.left(),
                            window,
                            cx,
                        ),
                        Axis::Vertical => state.resize_panel_at_handle(
                            ix,
                            e.position.y - panel.bounds.top(),
                            window,
                            cx,
                        ),
                    }
                    cx.notify();
                })
            }
        });

        // When any mouse up, stop dragging
        window.on_mouse_event({
            let group = self.group.clone();
            move |_: &MouseUpEvent, phase, window, cx| {
                if group.state.read(cx).resizing_panel_ix.is_none() {
                    return;
                }
                if phase.bubble() {
                    group.state.update(cx, |state, cx| state.done_resizing(cx));
                    (group.on_resize)(&group.state, window, cx);
                }
            }
        })
    }
}
