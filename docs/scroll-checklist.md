# Scrolling checklist

The scroll regions of the current layout:

| Region | Where | `id_salt` |
| --- | --- | --- |
| Settings body | Settings tab, whole page | `settings` |
| Home page | Home tab, whole page below 900 pt wide | `home_page` |
| Home controls | Home tab, right column above the pinned bar | `home_cards` |
| Home editor | Home tab, left column | `home_editor` |

There is no nested vertical `ScrollArea` anywhere. Each region has exactly one,
it is the outermost widget of the region (so the wheel works over the margins
too), and the centred max-width column is created inside it. The settings page
has one; the Home right column has one with the pinned Export bar below it; the
Home editor has one inside its card. Below 900 pt of width the two Home columns
stack into the single `home_page` area, and the column scroll areas are not used
at all. Every scroll area carries a unique `id_salt`, so their offsets are
stored separately and survive tab switches.

Run the app at each window size (drag the window, or set the size, rather than
maximising) and work through the steps below. Report anything that does not
scroll, scrolls the wrong region, or leaves a control unreachable.

## 900 × 600

- [ ] Settings: the wheel scrolls the page; the scrollbar appears on the right
      and can be dragged to the bottom.
- [ ] Settings: the last card ("About") is reachable, including its
      "Settings file" row and the "Open" link on the Logs row.
- [ ] Settings: the window title/canvas does not grow while scrolling; the
      sidebar stays put.
- [ ] Home: the controls (Model … File name) scroll with the wheel and with the
      scrollbar, and "File name" plus its extension suffix are reachable.
- [ ] Home: the Export button never moves or scrolls away; it stays pinned at
      the bottom of the right column, with the result line under it.
- [ ] Home: pasting long text scrolls inside the editor card only — the card
      border, the character count and the sidebar stay fixed.
- [ ] Home: the editor still accepts a click anywhere in its empty area and
      takes focus.

## 1280 × 720

- [ ] Settings: no scrollbar is shown when the content fits; the wheel does
      nothing at the top and the page never jitters.
- [ ] Settings: when the page does overflow (raise UI scale to 150 % in
      Appearance, or shrink the window slightly), it scrolls and the last card
      is still reachable.
- [ ] Home: with a short text the editor has no scrollbar and fills the card.
- [ ] Home: with long text only the editor scrolls; the wheel over the controls
      column scrolls the controls, never the editor.
- [ ] Home: the Export footer stays at the bottom of the column whether or not
      the controls overflow.
- [ ] Both tabs: switching Home → Settings → Home keeps each region's scroll
      offset (three independent ids), and neither region reports the other's
      position.

## Notes

- Below 900 pt of width the Home tab stacks (editor first, then the cards), so
  the page scrolls as a whole and the pinned bar sits at the bottom of that
  scroll area's column. Both layouts must keep the Export button reachable.
- UI scale above 100 % scales the layout, not the window, so the regions get
  proportionally less room and should scroll sooner — repeat the Home steps at
  150 % if anything looks off.
