# XMonad Architecture — Deep Dive

Research notes for porting XMonad's design to another language/system.

> **Attribution and licence.** The fenced Haskell blocks in this document are
> excerpts quoted verbatim from **xmonad 0.18.0** (modules `XMonad.Core`,
> `XMonad.StackSet`, `XMonad.Layout`, `XMonad.Operations`) for the purpose of
> study and commentary. xmonad is:
>
> Copyright (c) 2007, 2008 Spencer Janssen
> Copyright (c) 2007, 2008 Don Stewart
> Copyright (c) the xmonad contributors
>
> and is distributed under the **BSD 3-Clause License**. The full licence text
> is reproduced in `../LICENSE-xmonad` and applies to every quoted Haskell
> excerpt below. The surrounding analysis, diagrams, and the anomura engine
> itself are original work (see the repository `LICENSE`); anomura is an
> independent reimplementation, not a derived or endorsed product of the xmonad
> project.

Sources:
- `XMonad.Core` (xmonad-0.18.0)
- `XMonad.StackSet` (xmonad-0.18.0)
- `XMonad.Layout` (xmonad-0.18.0)
- `XMonad.Operations` (xmonad-0.18.0)
- HaskellWiki Guided Tour of XMonad source
- Huet, "Functional Pearl: The Zipper" (1997)
- McBride, "The Derivative of a Regular Type is its Type of One-Hole Contexts"

---

## 1. Overview: The ~1200-Line Window Manager

XMonad's core is split across four files:

| File            | Responsibility                                      | Purity   |
|-----------------|-----------------------------------------------------|----------|
| `StackSet.hs`   | Data model: workspaces, screens, windows, focus     | **Pure** |
| `Core.hs`       | X monad, LayoutClass, Message, ManageHook, config   | Mixed    |
| `Layout.hs`     | Built-in layouts (Tall, Full, Mirror, Choose)       | Mostly pure |
| `Operations.hs` | X11 effects: manage, refresh, sendMessage, windows  | Impure   |

The key insight: **StackSet.hs is 100% pure Haskell** — no IO, no X11, no
side effects. It's validated by QuickCheck. The entire window manager state
can be manipulated as a pure value. X11 side effects are confined to
`Operations.hs`.

---

## 2. The StackSet — Core Data Model

### 2.1 Type Definitions

```haskell
data StackSet i l a sid sd = StackSet
    { current  :: !(Screen i l a sid sd)    -- currently focused workspace
    , visible  :: [Screen i l a sid sd]     -- non-focused workspaces, visible in xinerama
    , hidden   :: [Workspace i l a]         -- workspaces not visible anywhere
    , floating :: Map a RationalRect        -- floating windows
    }

data Screen i l a sid sd = Screen
    { workspace    :: !(Workspace i l a)
    , screen       :: !sid
    , screenDetail :: !sd
    }

data Workspace i l a = Workspace
    { tag    :: !i
    , layout :: l
    , stack  :: Maybe (Stack a)
    }

data Stack a = Stack
    { focus :: !a        -- focused thing in this set
    , up    :: [a]       -- clowns to the left
    , down  :: [a]       -- jokers to the right
    }

data RationalRect = RationalRect !Rational !Rational !Rational !Rational
```

### 2.2 Type Parameters

The StackSet is parameterized over **five** type variables:

| Param | Meaning              | Concrete type in XMonad |
|-------|----------------------|------------------------|
| `i`   | Workspace tag        | `String` (WorkspaceId) |
| `l`   | Layout               | `Layout Window`        |
| `a`   | Window               | `Window` (X11 Window)  |
| `sid` | Screen ID            | `ScreenId` (newtype Int) |
| `sd`  | Screen detail        | `ScreenDetail` (wraps Rectangle) |

This means StackSet.hs is **completely independent** of X11 — you could
instantiate it with any types. The concrete instantiation is in Core.hs:

```haskell
type WindowSet   = StackSet WorkspaceId (Layout Window) Window ScreenId ScreenDetail
type WindowSpace = Workspace WorkspaceId (Layout Window) Window
type WorkspaceId = String
newtype ScreenId    = S Int
newtype ScreenDetail = SD { screenRect :: Rectangle }
```

### 2.3 The Zipper Pattern

The `Stack` type is a **list zipper** — it's the derivative of `[a]` in the
calculus-of-types sense. Instead of a list + index, you get a structure that
**tracks focus by construction**:

```
   +-- master:  < '7' >
up |            [ '2' ]
   +---------   [ '3' ]
focus:          < '4' >
dn +----------- [ '8' ]
```

The `up` list is stored **in reverse order**. This gives O(1) focus movement
in both directions:

```haskell
focusUp' :: Stack a -> Stack a
focusUp' (Stack t (l:ls) rs) = Stack l ls (t:rs)
focusUp' (Stack t []     rs) = Stack x xs []       -- wrap around
  where (x :| xs) = NE.reverse (t :| rs)

focusDown' :: Stack a -> Stack a
focusDown' = reverseStack . focusUp' . reverseStack

reverseStack :: Stack a -> Stack a
reverseStack (Stack t ls rs) = Stack t rs ls
```

Key operations and their complexities:

| Operation     | Complexity | Notes |
|---------------|-----------|-------|
| `focusUp`     | O(1), O(n) wrap | Move focus up |
| `focusDown`   | O(1), O(n) wrap | Move focus down |
| `insertUp`    | O(n)      | Duplicate check |
| `delete`      | O(1) current, O(n) general | |
| `swapUp`      | O(1), O(n) wrap | Swap with neighbor |
| `swapMaster`  | O(s)      | s = stack size |
| `peek`        | O(1)      | Get focused window |
| `integrate`   | O(n)      | Flatten to list |
| `differentiate`| O(n)     | List → Stack |

### 2.4 Flattening: integrate / differentiate

The names are a calculus pun (zipper = derivative, flattening = integration):

```haskell
integrate :: Stack a -> [a]
integrate (Stack x l r) = reverse l ++ x : r

integrate' :: Maybe (Stack a) -> [a]
integrate' = maybe [] integrate

differentiate :: [a] -> Maybe (Stack a)
differentiate []     = Nothing
differentiate (x:xs) = Just $ Stack x [] xs
```

### 2.5 StackSet-Level Focus: Another Zipper

The StackSet itself is **also** a zipper — but over workspaces, not windows.
The `current` field is the "hole" (focused workspace), `visible` are other
on-screen workspaces, and `hidden` are off-screen.

```
StackSet:
  current ──→ Screen (Workspace "1" layout (Just stack)) screenId screenDetail
  visible ──→ [Screen (Workspace "2" ...) ...]     -- Xinerama screens
  hidden  ──→ [Workspace "3" ..., Workspace "4" ...]
  floating ─→ Map window → RationalRect
```

This gives **focus-correct-by-construction at two levels**:
1. Which workspace is focused → always `current`
2. Which window is focused on a workspace → always `stack.focus` (if non-empty)

### 2.6 Xinerama Support

`visible` workspaces are on physical screens but don't have keyboard focus.
`Screen` wraps a `Workspace` with screen identity:

```haskell
-- view: switch focus to workspace i
view :: (Eq s, Eq i) => i -> StackSet i l a s sd -> StackSet i l a s sd
view i s
    | i == currentTag s = s                           -- already current
    | Just x <- find match (visible s)                -- on another screen
    = s { current = x
        , visible = current s : deleteBy (equating screen) x (visible s) }
    | Just x <- find ((i==).tag) (hidden s)           -- hidden workspace
    = s { current = (current s) { workspace = x }
        , hidden = workspace (current s) : deleteBy (equating tag) x (hidden s) }
    | otherwise = s                                    -- not found

-- greedyView: always bring workspace to current screen (swap if visible)
greedyView :: (Eq s, Eq i) => i -> StackSet i l a s sd -> StackSet i l a s sd
```

### 2.7 Floating Windows

Floating windows are tracked in a separate `Map a RationalRect`. Crucially,
**floating windows are also in a workspace stack** — the map is an overlay.
This means float/sink is just insert/delete on the map:

```haskell
float :: Ord a => a -> RationalRect -> StackSet i l a s sd -> StackSet i l a s sd
float w r s = s { floating = M.insert w r (floating s) }

sink :: Ord a => a -> StackSet i l a s sd -> StackSet i l a s sd
sink w s = s { floating = M.delete w (floating s) }
```

### 2.8 All Operations Are Pure

**Every function in StackSet.hs is pure.** They take a StackSet and return a
new StackSet. There is zero IO. The module doesn't import anything from X11.

```haskell
-- Signature pattern: pure transformations
focusUp    :: StackSet i l a s sd -> StackSet i l a s sd
insertUp   :: Eq a => a -> StackSet i l a s sd -> StackSet i l a s sd
delete     :: Ord a => a -> StackSet i l a s sd -> StackSet i l a s sd
shift      :: (Ord a, Eq s, Eq i) => i -> StackSet i l a s sd -> StackSet i l a s sd
view       :: (Eq s, Eq i) => i -> StackSet i l a s sd -> StackSet i l a s sd
```

The bridge to IO is `Operations.windows`:

```haskell
-- Operations.hs — the ONE function that applies pure changes to the real world
windows :: (WindowSet -> WindowSet) -> X ()
```

This is the MVC pattern: `StackSet` is the Model, `windows` applies the
transform and calls `refresh` (the View), and key bindings are the Controller.

---

## 3. The X Monad

```haskell
newtype X a = X (ReaderT XConf (StateT XState IO) a)
    deriving (Functor, Applicative, Monad, MonadFail, MonadIO,
              MonadState XState, MonadReader XConf)
```

Three layers:
- **IO** at the base — for X11 communication
- **StateT XState** — mutable runtime state
- **ReaderT XConf** — read-only configuration (set once at startup)

### XState (mutable)

```haskell
data XState = XState
    { windowset        :: !WindowSet                     -- the core data model
    , mapped           :: !(Set Window)                  -- set of mapped (visible) windows
    , waitingUnmap     :: !(Map Window Int)              -- pending UnmapEvent count
    , dragging         :: !(Maybe (Position -> Position -> X (), X ()))
    , numberlockMask   :: !KeyMask
    , extensibleState  :: !(Map String (Either String StateExtension))
    }
```

### XConf (read-only)

```haskell
data XConf = XConf
    { display       :: Display
    , config        :: !(XConfig Layout)
    , theRoot       :: !Window
    , normalBorder  :: !Pixel
    , focusedBorder :: !Pixel
    , keyActions    :: !(Map (KeyMask, KeySym) (X ()))
    , buttonActions :: !(Map (KeyMask, Button) (Window -> X ()))
    , mouseFocused  :: !Bool
    , mousePosition :: !(Maybe (Position, Position))
    , currentEvent  :: !(Maybe Event)
    , directories   :: !Directories
    }
```

### XConfig (user configuration)

```haskell
data XConfig l = XConfig
    { normalBorderColor  :: !String
    , focusedBorderColor :: !String
    , terminal           :: !String
    , layoutHook         :: !(l Window)          -- THE LAYOUT
    , manageHook         :: !ManageHook           -- new window rules
    , handleEventHook    :: !(Event -> X All)     -- X event handler
    , workspaces         :: ![String]
    , modMask            :: !KeyMask
    , keys               :: !(XConfig Layout -> Map (ButtonMask, KeySym) (X ()))
    , mouseBindings      :: !(XConfig Layout -> Map (ButtonMask, Button) (Window -> X ()))
    , borderWidth        :: !Dimension
    , logHook            :: !(X ())              -- called after every state change
    , startupHook        :: !(X ())
    , focusFollowsMouse  :: !Bool
    , clickJustFocuses   :: !Bool
    , clientMask         :: !EventMask
    , rootMask           :: !EventMask
    , handleExtraArgs    :: !([String] -> XConfig Layout -> IO (XConfig Layout))
    , extensibleConf     :: !(Map TypeRep ConfExtension)
    }
```

---

## 4. The LayoutClass Typeclass

### 4.1 Full Definition

```haskell
class (Show (layout a), Typeable layout) => LayoutClass (layout :: Type -> Type) a where

    runLayout :: Workspace WorkspaceId (layout a) a
              -> Rectangle
              -> X ([(a, Rectangle)], Maybe (layout a))

    doLayout :: layout a -> Rectangle -> Stack a
             -> X ([(a, Rectangle)], Maybe (layout a))

    pureLayout :: layout a -> Rectangle -> Stack a -> [(a, Rectangle)]

    emptyLayout :: layout a -> Rectangle
                -> X ([(a, Rectangle)], Maybe (layout a))

    handleMessage :: layout a -> SomeMessage -> X (Maybe (layout a))

    pureMessage :: layout a -> SomeMessage -> Maybe (layout a)

    description :: layout a -> String
```

### 4.2 Default Implementation Chain

The methods have a dependency/default structure:

```
runLayout (entry point — the only thing the core calls)
  │
  ├── if stack is non-empty → doLayout
  │                              │
  │                              └── default: calls pureLayout, returns Nothing
  │                                              │
  │                                              └── default: [(focus, fullRect)]
  │
  └── if stack is empty → emptyLayout
                              │
                              └── default: return ([], Nothing)

handleMessage (entry point for messages)
  │
  └── default: return (pureMessage layout msg)
                          │
                          └── default: Nothing (ignore all messages)

description
  │
  └── default: show layout
```

**Critical rule**: External code should ONLY call `runLayout`, `handleMessage`,
and `description`. Never call `doLayout` or `pureMessage` directly — those are
implementation hooks.

### 4.3 The Pure/Impure Split

A layout author picks their level of purity:

| Implement this... | You get...                                        |
|-------------------|---------------------------------------------------|
| `pureLayout`      | No IO, no state changes. Simplest.                |
| `doLayout`        | Access to X monad. Can return modified layout.     |
| `runLayout`       | Access to full Workspace info. Rare.               |
| `pureMessage`     | Handle messages without IO. Testable.              |
| `handleMessage`   | Handle messages with X monad access.               |

The return type `Maybe (layout a)` is key: `Nothing` means "I didn't change",
`Just newLayout` means "replace me with this". This is how layouts carry
**private state** — the state lives in the layout value itself, and a new
version is returned when it changes.

### 4.4 Concrete Example: Tall

```haskell
data Tall a = Tall
    { tallNMaster        :: !Int       -- windows in master pane
    , tallRatioIncrement :: !Rational  -- resize step (e.g. 3/100)
    , tallRatio          :: !Rational  -- master/slave split (e.g. 1/2)
    }

instance LayoutClass Tall a where
    pureLayout (Tall nmaster _ frac) r s = zip ws rs
      where
        ws = W.integrate s
        rs = tile frac r nmaster (length ws)

    pureMessage (Tall nmaster delta frac) m =
        msum [ fmap resize     (fromMessage m)
             , fmap incmastern (fromMessage m) ]
      where
        resize Shrink             = Tall nmaster delta (max 0 $ frac - delta)
        resize Expand             = Tall nmaster delta (min 1 $ frac + delta)
        incmastern (IncMasterN d) = Tall (max 0 (nmaster + d)) delta frac

    description _ = "Tall"
```

The `tile` function does the actual rectangle math:

```haskell
tile :: Rational -> Rectangle -> Int -> Int -> [Rectangle]
tile f r nmaster n
    | n <= nmaster || nmaster == 0 = splitVertically n r
    | otherwise = splitVertically nmaster r1
               ++ splitVertically (n - nmaster) r2
  where (r1, r2) = splitHorizontallyBy f r
```

**Note**: `Tall` implements ONLY `pureLayout` and `pureMessage`. It never
touches the X monad. It is completely testable with QuickCheck.

### 4.5 Full Layout (trivial)

```haskell
data Full a = Full

instance LayoutClass Full a
    -- uses ALL defaults:
    -- pureLayout _ r s = [(focus s, r)]  — show focused window fullscreen
    -- pureMessage _ _ = Nothing          — ignore all messages
```

### 4.6 Mirror (layout combinator)

```haskell
newtype Mirror l a = Mirror (l a)

instance LayoutClass l a => LayoutClass (Mirror l) a where
    runLayout (Workspace i (Mirror l) ms) r =
        (map (second mirrorRect) *** fmap Mirror)
            `fmap` runLayout (Workspace i l ms) (mirrorRect r)

    handleMessage (Mirror l) = fmap (fmap Mirror) . handleMessage l

    description (Mirror l) = "Mirror " ++ description l

mirrorRect :: Rectangle -> Rectangle
mirrorRect (Rectangle rx ry rw rh) = Rectangle ry rx rh rw
```

Pattern: mirror the input rectangle, run the inner layout, mirror the output
rectangles. This is a **layout modifier** — it wraps another layout.

---

## 5. The Existential Layout Wrapper

Different workspaces can have different layout types, but Haskell is strongly
typed. Solution: an **existential type** that hides the concrete layout:

```haskell
data Layout a = forall l. (LayoutClass l a, Read (l a)) => Layout (l a)
```

This means:
- A `Layout a` can hold ANY type that implements `LayoutClass` and `Read`
- The concrete type `l` is hidden (existential)
- You can only interact with it through the `LayoutClass` interface
- `Read` is required for serialization across restarts

The `Layout` type itself is an instance of `LayoutClass` that delegates:

```haskell
instance LayoutClass Layout Window where
    runLayout (Workspace i (Layout l) ms) r =
        fmap (fmap Layout) `fmap` runLayout (Workspace i l ms) r
    handleMessage (Layout l) = fmap (fmap Layout) . handleMessage l
    description (Layout l) = description l
```

---

## 6. The Message System

### 6.1 Extensible Messages via Typeable

```haskell
class Typeable a => Message a

data SomeMessage = forall a. Message a => SomeMessage a

fromMessage :: Message m => SomeMessage -> Maybe m
fromMessage (SomeMessage m) = cast m   -- dynamic type check!
```

This is the **extensible exception pattern** (Marlow 2006) applied to messages.
Any type can be a Message — you just declare `instance Message MyType`. The
`SomeMessage` existential wraps it for transport. Recipients use `fromMessage`
to attempt a downcast:

```haskell
-- In Tall's pureMessage:
pureMessage (Tall nmaster delta frac) m =
    msum [ fmap resize     (fromMessage m)   -- try as Resize
         , fmap incmastern (fromMessage m) ]  -- try as IncMasterN
```

If the message isn't the right type, `fromMessage` returns `Nothing`, and
`msum` tries the next option.

### 6.2 Built-in Messages

```haskell
-- Layout.hs
data Resize = Shrink | Expand
instance Message Resize

newtype IncMasterN = IncMasterN Int
instance Message IncMasterN

data ChangeLayout = FirstLayout | NextLayout
instance Message ChangeLayout

newtype JumpToLayout = JumpToLayout String
instance Message JumpToLayout

-- Core.hs
data LayoutMessages = Hide | ReleaseResources
instance Message LayoutMessages

instance Message Event   -- raw X11 events are also messages!
```

### 6.3 Message Dispatch (Operations.hs)

```haskell
sendMessage :: Message a => a -> X ()
-- Wraps the message in SomeMessage, calls handleMessage on the current
-- workspace's layout, and refreshes if the layout changed.

broadcastMessage :: Message a => a -> X ()
-- Sends to ALL layouts (all workspaces), no refresh.

sendMessageWithNoRefresh :: Message a => a -> WindowSpace -> X ()
-- Sends to a specific workspace's layout, no refresh.
```

---

## 7. The Choose Combinator (|||)

The `|||` operator lets users switch between layouts:

```haskell
(|||) :: l a -> r a -> Choose l r a
(|||) = Choose CL

data Choose l r a = Choose CLR (l a) (r a)
data CLR = CL | CR   -- which sub-layout is active
```

This forms a **binary tree of layouts**. The default config is:

```haskell
layoutHook = Tall 1 (3/100) (1/2) ||| Mirror (Tall 1 (3/100) (1/2)) ||| Full
-- type: Choose Tall (Choose (Mirror Tall) Full)
```

`Choose` handles `NextLayout`, `FirstLayout`, and `JumpToLayout` messages to
switch between its children. When switching away from a layout, it sends
`Hide` to the outgoing layout.

---

## 8. ManageHook and EventHook

### 8.1 ManageHook

```haskell
type ManageHook = Query (Endo WindowSet)

newtype Query a = Query (ReaderT Window X a)
    deriving (Functor, Applicative, Monad, MonadReader Window, MonadIO)
```

A `ManageHook` is a function that:
1. Receives a new window (via `ReaderT Window`)
2. Has access to the X monad (can query window properties)
3. Returns an `Endo WindowSet` — a **pure transformation** on the window set

```haskell
-- Example ManageHook usage (from xmonad-contrib):
manageHook = composeAll
    [ className =? "Firefox" --> doShift "web"
    , isDialog              --> doFloat
    , isFullscreen          --> doFullFloat
    ]
```

The `Endo` newtype means ManageHooks compose via `<>` (monoid):

```haskell
newtype Endo a = Endo { appEndo :: a -> a }
-- mempty  = Endo id
-- mappend = Endo (f . g)
```

### 8.2 EventHook

```haskell
handleEventHook :: !(Event -> X All)
```

Receives raw X11 events. Returns `All True` if the default handler should
also run, `All False` to suppress it. Multiple hooks compose with `mappend`:
`All True <> All False = All False`.

### 8.3 LogHook

```haskell
logHook :: !(X ())
```

Called after every state change (after `windows` calls `refresh`). Used for
status bars (e.g., xmobar, polybar integration via `XMonad.Hooks.DynamicLog`).

---

## 9. The Operations Bridge (Pure → Impure)

### 9.1 The `windows` Function

This is **the** critical function — the bridge between pure StackSet
operations and X11 reality:

```haskell
windows :: (WindowSet -> WindowSet) -> X ()
```

It:
1. Takes a **pure** function that transforms the WindowSet
2. Applies it to the current state
3. Calls `refresh` to sync X11 with the new state

### 9.2 The `refresh` Function

```haskell
refresh :: X ()
```

This is the **view** in MVC:
1. For each visible workspace, calls `runLayout` to get window positions
2. Hides windows that shouldn't be visible
3. Reveals and positions windows that should be visible
4. Applies floating window positions (overriding tiled positions)
5. Sets X11 focus to the focused window
6. Sets border colors
7. Calls `logHook`

### 9.3 Window Management

```haskell
manage :: Window -> X ()
-- Add window to current workspace, set border, event mask, call manageHook

unmanage :: Window -> X ()
-- Remove window from whatever workspace it's on

kill :: X ()
-- Send WM_DELETE_WINDOW or XKillClient to focused window
```

---

## 10. State Serialization and Restart

XMonad supports **hot restart** — recompile and restart without losing window
state.

```haskell
data StateFile = StateFile
    { sfWins :: StackSet WorkspaceId String Window ScreenId ScreenDetail
    , sfExt  :: [(String, String)]
    }
```

Note: layouts are serialized as `String` (their `show` representation), then
parsed back using `Read`. This is why `Read (l a)` is required in the `Layout`
existential.

```haskell
writeStateToFile :: X ()
readStateFile :: (LayoutClass l Window, Read (l Window))
              => XConfig l -> X (Maybe XState)
restart :: String -> Bool -> X ()
```

---

## 11. Architecture Diagram

```mermaid
flowchart TD
    UC["<b>User Config (XConfig)</b><br/>layoutHook · manageHook · handleEventHook<br/>keys · logHook · ..."]

    subgraph XM["X Monad (Core.hs): ReaderT XConf (StateT XState IO)"]
        direction LR
        XCONF["<b>XConf</b> (read-only)<br/>display · config<br/>theRoot · borders"]
        XSTATE["<b>XState</b> (mutable)<br/>windowset :: WindowSet  &lt;-- THE MODEL<br/>mapped :: Set Window<br/>dragging :: Maybe ...<br/>extensibleState :: Map ..."]
    end

    subgraph MODS["Modules dispatched by the X monad"]
        direction LR
        SS["<b>StackSet.hs</b> (PURE)<br/><br/>StackSet: current · visible<br/>hidden · floating<br/><br/>Stack (zipper): focus · up · down<br/><br/>view · focusUp/Down · insertUp<br/>delete · shift · swap* · float/sink"]
        LAY["<b>Layout.hs</b> (mostly pure)<br/><br/>Tall · Full · Mirror · Choose · tile<br/><br/>LayoutClass · Message<br/>SomeMessage · fromMessage<br/><br/>Resize · IncMasterN<br/>ChangeLayout · JumpToLayout"]
        OPS["<b>Operations.hs</b> (IMPURE)<br/><br/>windows :: (WS to WS) to X ()<br/>refresh · manage<br/>sendMessage · float<br/><br/>X11 calls: mapWindow · unmapWindow<br/>moveResizeWindow · setInputFocus<br/>configureWindow"]
    end

    UC --> XM
    XM --> SS
    XM --> LAY
    XM --> OPS
```

---

## 12. Key Design Patterns for Porting

### 12.1 The Zipper

The Stack zipper can be ported to any language. The key invariant:
**a non-empty Stack always has exactly one focused element.**

```
// Pseudocode
struct Stack<T> {
    focus: T,
    up:    Vec<T>,   // reversed!
    down:  Vec<T>,
}

fn integrate(s: &Stack<T>) -> Vec<T> {
    s.up.iter().rev().chain(once(&s.focus)).chain(s.down.iter())
}

fn focus_up(s: Stack<T>) -> Stack<T> {
    match s.up.pop() {
        Some(l) => Stack { focus: l, up: s.up, down: [s.focus, ...s.down] },
        None    => { /* reverse and wrap */ }
    }
}
```

### 12.2 Pure Core + Impure Shell

The StackSet is the model. All layout logic should be pure functions:
`(layout, rectangle, stack) → [(window, rectangle)]`. Side effects are
confined to a thin shell that:
1. Applies pure WindowSet transforms
2. Calls layout to get window positions
3. Maps the positions to platform API calls

### 12.3 Existential Layout Wrapper

In a language without Haskell's type system, use a **trait object** (Rust),
**interface** (Go/Java/TypeScript), or **protocol** (Swift/Python). The key
is that the layout hook is a single value that can be any layout type, and
you interact with it only through the layout interface.

### 12.4 Extensible Message System

The `Message` / `SomeMessage` / `fromMessage` pattern is essentially:
- Wrap any typed value in an `Any`-like container
- Attempt a dynamic downcast when receiving

In Rust: `Box<dyn Any>` + `downcast_ref::<T>()`
In TypeScript: discriminated unions or `instanceof` checks
In Python: just pass objects and use `isinstance()`

### 12.5 ManageHook as Endomorphism

The ManageHook pattern — `Query (Endo WindowSet)` — means manage hooks
produce **pure WindowSet transformations** from impure queries. The impure
part (reading window properties) produces a pure function that modifies
state. This keeps the state modification testable.

### 12.6 Layout State via Return Value

Layouts carry state by returning `Maybe (newSelf)`. This avoids mutable
layout objects. In an imperative port, you might use mutable layouts
instead, but the functional approach enables:
- Easy serialization (show/read for hot restart)
- Easy testing (compare layout values)
- No hidden mutation

---

## 13. The Event Loop (Simplified)

```
1. Initialize X11 connection
2. Build initial StackSet from config
3. Call startupHook
4. Loop:
   a. Wait for X11 event
   b. Dispatch:
      - KeyPress       → look up in keyActions, run X () action
      - ButtonPress    → look up in buttonActions
      - MapRequest     → manage new window (→ manageHook → windows)
      - DestroyNotify  → unmanage window (→ windows)
      - UnmapNotify    → unmanage window
      - ConfigureReq   → if floating, allow resize; else ignore
      - Expose/other   → handleEventHook
   c. Most handlers end by calling `windows someTransform` which:
      i.   Applies the pure transform to windowset
      ii.  Calls runLayout for visible workspaces
      iii. Maps/unmaps/moves/resizes windows via X11
      iv.  Sets focus and borders
      v.   Calls logHook
```

---

## 14. Summary of Key Types for Porting

| XMonad Type | Role | Port As |
|-------------|------|---------|
| `StackSet i l a sid sd` | Window manager state | Struct with 5 type params |
| `Stack a` | Focused list (zipper) | Struct { focus, up, down } |
| `Workspace i l a` | Workspace = tag + layout + stack | Struct |
| `Screen i l a sid sd` | Workspace on a physical screen | Struct wrapping Workspace |
| `LayoutClass` | Layout interface | Trait/Interface |
| `Layout a` | Existential layout wrapper | Trait object / Box<dyn> |
| `Message` / `SomeMessage` | Typed message passing | Any + downcast |
| `X a` | Effect monad | Reader + State + IO (or just methods on a context object) |
| `ManageHook` | New-window rules | `fn(Window) -> fn(WindowSet) -> WindowSet` |
| `Query a` | Window property query | `fn(Window, &XConn) -> a` |
| `Endo WindowSet` | Pure state transform | `fn(WindowSet) -> WindowSet` |