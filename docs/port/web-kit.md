# The local kit (`web/app/host/`)

The old pages imported parts of the server's web app (`@wms/app/...`). A view is a static app in an isolated frame with no
token and only the view bridge, so those imports now resolve to this small kit. Same names and props as the server's; nothing in
it talks to the server except through `web/app/api.ts` (witty.call) and the bridge. English only (`host/i18n.ts`: `t` fills
`{name}`), no router of the server (the view's `MemoryRouter`, `boot.tsx`), no token, no server keys in localStorage (only
`wittyplay.*`).

`npx tsc --noEmit -p . | grep web/app/host` is clean. `web/hostcss.test.mjs` passes (settings rules are scoped under `.play-kit`,
the display:contents wrapper `AppProvider` renders).

## What is here and what it replaces

| File | Replaces | Notes / simplified |
|---|---|---|
| `api.ts` | server `api.ts` | re-exports `api`, `ApiError`, `upload`; types `Item`, `Library`, `User`, `UserView`, `ArtCandidate`; `fmtDateTime`, `profileName`, `cornerName`; `download(path, name)` saves a text route answer via `witty.save`. **No** `posterUrl/mediaUrl/mediaUrlQ/backdropUrl/artPreviewUrl/getToken/serverBase/uploadFile/downloadFile`. |
| `state.tsx` | server `state.tsx` | `AppProvider({hello, children})`, `useApp()` -> `{user, libraries, refreshLibraries, brandName:'WittyPlay', tv, ...}`. `user` is read from `hello.person` (id, name, displayName, isAdmin|admin|role==='admin'); libraries from `api.get('/libraries')` (failure -> `[]`). `toast(text, tone | {tone, ms, action})`: plain ones go to `witty.notify`; one with an `action` (Undo) is drawn here (`ToastHost`). Renders `AskHost` + `ToastHost`. |
| `ui/*` | server `ui/` | Button, IconButton, LinkButton, Tooltip, Field/Input/Select/Switch/Textarea, Segmented/Tabs/Chip(s), Dialog/Sheet/ask/useBackCloses, Menu, Toast, Card, CardRow, EmptyState, LoadError, Notice, Progress, Spinner, Skeleton*, PageSkeleton/shapeFor, RowSheet. Dialogs do their own focus handling (in, Tab trapped, Escape/Back closes, focus returns). `useBackCloses` pushes a history entry when the frame allows it and does nothing otherwise. `useUserPref` is plain localStorage (`wittyplay.ui.<key>`), not synced to the server. `ui/spatial` (`isBackKey`, `ranked`) and `ui/gamepad` (`setPadSwap`) are the server's, unchanged. `LoadError` has no module-missing / outdated-module detection. |
| `icons.tsx` | server `icons.tsx` | unchanged. |
| `components/common.tsx` | server `components/common` | `Spinner, EmptyState, LoadError, CardRow, PageSkeleton, SkeletonGrid, Placeholder, ScanButton (admin only), Brand (plain name, no brand colouring)`. |
| `components/{LegalNote,WebLink,HelpLink,ModuleMissing,LibraryHeader,ScanControl}` | same | `LegalNote` carries the server's words for general/webResults/metadata/games/cores/logos/logosBrief/flashing; its "Legal" link opens the host's page (`witty.navigate('/settings/legal')`). `HelpLink` -> `witty.navigate('/help/<to>')`. `ModuleMissing` is a plain notice (no installer; a view runs inside its module). `LibraryHeader` has no sticky sub-bar. |
| `components/BrandLogo.tsx` | server `BrandLogo` | `lookupLogo/useLogo/forgetLogos/logoVariant` as before (lookup = `api.post('/logos/lookup')`, which is a PENDING route: until it exists every logo answers "none" and the name shows). `logoImageUrl(l, variant)` returns the **route path** (`/logos/{id}/image?...`), not an address: use `useLogoImage(l, variant)` (new) or `binaryUrl(path)` for an `<img src>`. |
| `components/ArtworkPicker.tsx`, `components/edit/LogoChooser.tsx` | same | Compact local versions: pick from candidates, add by address, or by file when the page gives `stage`. No poster maker, no frame-from-video, no logo search. A candidate `https://` URL is shown as is (the frame's CSP may block it); other candidates go through `useBinaryUrl`. `ChangeLogoButton` uploads with `upload('PUT', '/logos/{id}/upload', file)` and removes with `DELETE /logos/{id}` (both PENDING routes). |
| `pages/settings/ui.tsx` | server settings ui | `PageHead, Section, Row, Switch, SaveBar` (+ `sectionId`). No contents strip, no `useServerSettings`. |
| `pages/setup/{parts,plan}` | setup wizard parts | `StepHead, StepActions, LaterNote, ChoiceCards, ...`, `StepProps/StepInfo/Facts` (loose), `GAMES_LINE`. |
| `spec/{model,types}`, `spec/SpecPage.tsx` | SDUI spec pages | `model`/`types` unchanged. `SpecPage` draws rows/chips/cards/fields/notes plainly with the same props (`page, onAction, onField, handled, after, embedded, bare, before`); page actions are plain buttons, a `qr` field shows its text. |
| `shell/useNav.tsx`, `shell/navModel.ts` | server nav | `useMedia(query)` is real. `useMenu()` always answers `{server:false, all:[], rows:[]}` (a view cannot see the host's menu), so "is WittyPlay in the menu" is "no". `isPlayEntry` is real. |
| `tvmode/mode.ts` | TV mode | `useTvMode`, `setTvMode`: on with `?tv=1` (off `?tv=0`) else the last choice on this device (`wittyplay.tvmode`); sets `html.tv-mode/.ten-foot/.using-controller`. |
| `tv.ts`, `theme.ts`, `errorReport.ts`, `myLimits.ts` | server | `focusFirst()` (first control of `#main`/`#root`), `setPlayMode(on)` (toggles `html.play-mode` only; the view's look is the host's tokens), `reportClient/setLogSession` (console.warn/error once per message, no server log), `useMyLimits() -> null`, `featureOff(...) -> false`. |
| `remote/pageTargets.ts`, `remote/RemoteHost.tsx` | remote control | **Do nothing yet**: `useGameRemote` is a no-op and `openPlayOn` only `console.warn`s, because the view bridge has no message for "a remote stopped this game" or "open the host's Play on another device chooser". Needs a bridge feature; until then the game menu entry could be hidden. |
| `sdui/render/{glyphs,cardRoute,icons}`, `sdui/regions.ts` | SDUI renderer contexts | Server files, unchanged: `GlyphContext, RowLayoutContext, TabsContext, GameArtContext, CardRouteContext`, `sduiIcon`, `usePageRegions/dockCurrent`. Pure React contexts, no host dependency. |
| `base.css` | the server's stylesheet | see below. |

## base.css

Tokens: the server's design tokens (`--sp-*`, `--text-*`, `--r-*`, `--z-*`, `--dur-*`, `--tv-*`, ...) with colours from the host's
`--wk-*` tokens (bg, bg2, bg3, bg4, fg, fg2, fg3, accent, accentFg, accentText, danger, ok, warn, radius, focus, borderStrong) and
fallbacks, dark by default and light under `html[data-mode='light']`. Limit: `--bg-rgb` / `--accent-rgb` (used for translucent
mixes) only follow the mode, not a custom `--wk-bg`.

The rules for the shared parts were extracted from the server's `styles.css, ui/ui.css, design2.css, oobe.css, settings*.css,
setup.css, spec.css, scancontrol/libraryheader/artpicker/brandlogo/helplink.css`, keeping only selectors whose classes the TSX under
`web/` mentions, dropping `url()`, `@font-face`, theme/look/frame selectors. No `@import`, nothing outside. If a page-porter adds a
shared class that looks unstyled, say so and it is added here (the extraction script is not part of the repo).

## For page-porters

- Replace `posterUrl/mediaUrl/backdropUrl/artPreviewUrl` with `useItemImage(item.id, 'primary'|'backdrop'|'thumb', width)` or
  `useBinaryUrl(path)` (`web/app/pictures.ts`); replace `uploadFile(path, blob)` with `upload(method, path, blob)` (`web/app/api.ts`);
  `downloadFile` with `download(path, name)` (`host/api`); `logoImageUrl` in an `<img src>` with `useLogoImage`.
- Delete usages of `spec/*`, `sdui/render/glyphs` contexts and `sdui/regions` that only exist for the SDUI spec pages (the old
  `web/app/spec/specs/*.ts` and `web/tests/specs.test.ts` are removed by their owner; those pages become `screens.json` pages on the
  server side). The kit keeps minimal working exports so nothing breaks before then.
- `useApp().user.isAdmin` depends on what `hello.person` carries; check the real shape once the host sends it.
- Routes the kit calls that api.json does not have yet (PENDING in `web/app/api.ts` or missing): `/libraries`, `/libraries/{id}/scan`,
  `/logos/lookup`, `/logos/{id}/image`, `/logos/{id}/upload`, `DELETE /logos/{id}`.
