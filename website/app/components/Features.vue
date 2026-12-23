<script setup lang="ts">
// The pictures are small pieces of the app, drawn with its own colors and sample tables.
const spending = [
  ['Rent', '$2,400.00'],
  ['Groceries', '$650.00'],
  ['Dining out', '$300.00'],
]
const left = [
  ['Groceries', '$650.00', '$583.42', '$66.58'],
  ['Dining out', '$300.00', '$352.80', '-$52.80'],
  ['Utilities', '$220.00', '$241.10', '-$21.10'],
]
const tints = ['gray', 'red', 'orange', 'yellow', 'green', 'teal', 'blue', 'purple', 'pink']
</script>

<template>
  <section class="features" aria-label="Features">
    <article class="feature wide">
      <div class="words">
        <h2>Formulas</h2>
        <p>There are over 100 functions in here. You’ll probably only use SUM and AVERAGE.</p>
      </div>
      <div class="picture" aria-hidden="true">
        <div class="sheet formula">
          <template v-for="([name, amount], i) in spending" :key="name">
            <span>{{ name }}</span>
            <span class="num ref" :class="{ first: i === 0, last: i === spending.length - 1 }">{{ amount }}</span>
          </template>
          <b>Total</b>
          <span class="num editing">=SUM(<i>B2:B4</i>)</span>
        </div>
        <div class="hint"><b>SUM</b>(range, …)</div>
      </div>
    </article>

    <article class="feature">
      <div class="words">
        <h2>Formatting</h2>
        <p>Make the good numbers green and the bad ones red.</p>
      </div>
      <div class="picture" aria-hidden="true">
        <div class="swatches">
          <span v-for="tint in tints" :key="tint" :class="[tint, { on: tint === 'green' }]" />
        </div>
        <div class="sheet formats">
          <b class="green">Left over</b><b class="num green ink">$2,739.96</b>
          <span>Savings rate</span><span class="num">40.3%</span>
          <span>Dining out</span><span class="num red ink">-$52.80</span>
          <span>First day</span><span class="num">Apr 10, 2027</span>
        </div>
      </div>
    </article>

    <article class="feature">
      <div class="words">
        <h2>Sorting</h2>
        <p>Put the big numbers at the top.</p>
      </div>
      <div class="picture" aria-hidden="true">
        <div class="sheet sorted">
          <template v-for="row in left" :key="row[0]">
            <span>{{ row[0] }}</span><span class="num">{{ row[1] }}</span><span class="num">{{ row[2] }}</span>
          </template>
        </div>
        <div class="menus">
          <div class="menu">
            <span>Sort Ascending By<em /></span>
            <span class="on">Sort Descending By<em /></span>
          </div>
          <div class="menu sub">
            <span>Column A</span>
            <span class="on">Column B</span>
            <span>Column C</span>
          </div>
        </div>
      </div>
    </article>

    <article class="feature wide">
      <div class="words">
        <h2>Claude and ChatGPT</h2>
        <p>If adding a column sounds like work, ask one of them to do it.</p>
      </div>
      <div class="picture" aria-hidden="true">
        <p class="ask">Add a column for what’s left in each category</p>
        <div class="sheet columns">
          <b>Category</b><b class="num">Budget</b><b class="num">Actual</b><b class="num new first">Left</b>
          <template v-for="(row, i) in left" :key="row[0]">
            <span>{{ row[0] }}</span><span class="num">{{ row[1] }}</span><span class="num">{{ row[2] }}</span>
            <span class="num new" :class="{ last: i === left.length - 1, red: i > 0 }">{{ row[3] }}</span>
          </template>
        </div>
      </div>
    </article>

    <article class="feature half">
      <div class="words">
        <h2>Sync</h2>
        <p>Pick a folder in Dropbox, Nextcloud or any other synced folder. There’s no account to create.</p>
      </div>
      <div class="picture" aria-hidden="true">
        <div class="menu places">
          <span>On This Computer Only</span>
          <hr>
          <span class="checked">Dropbox</span>
          <span>Dropbox</span>
          <span>Choose Folder…</span>
        </div>
      </div>
    </article>

    <article class="feature half">
      <div class="words">
        <h2>CSV</h2>
        <p>For your friends who still use Excel.</p>
      </div>
      <div class="picture" aria-hidden="true">
        <pre class="csv">Category,Budget,Actual
Rent,2400,2400
Groceries,650,583.42
Dining out,300,352.8
Utilities,220,241.1</pre>
      </div>
    </article>
  </section>
</template>

<style>
.features { display: grid; grid-template-columns: repeat(6, 1fr); margin-top: 32px; border: solid var(--line); border-width: 1px 0 0 1px; }
.feature { grid-column: span 2; display: flex; flex-direction: column; gap: 32px; min-width: 0; padding: 32px; border: solid var(--line); border-width: 0 1px 1px 0; }
.feature.wide { grid-column: span 4; }
.feature.half { grid-column: span 3; flex-direction: row; align-items: center; gap: 24px; }
.feature.half > * { flex: 1; min-width: 0; }

.words h2 { font-size: 17px; font-weight: 600; line-height: 1.3; letter-spacing: -0.015em; }
.words p { max-width: 26em; margin-top: 2px; color: var(--muted); font-size: 15px; text-wrap: pretty; }

.picture { position: relative; display: flex; flex: 1; flex-direction: column; justify-content: center; font-size: 13px; line-height: 19px; cursor: default; user-select: none; }

/* Pieces of the grid */
.sheet { display: grid; background: var(--bg); border: solid var(--line); border-width: 1px 0 0 1px; }
.sheet > * { position: relative; min-width: 0; padding: 7px 10px; border: solid var(--line); border-width: 0 1px 1px 0; white-space: nowrap; }
.sheet b { font-weight: 600; }
.num { text-align: right; font-variant-numeric: tabular-nums; }
.formula { grid-template-columns: 1fr 1fr; }
.formats { grid-template-columns: 1.1fr 1fr; }
.columns { grid-template-columns: 1.3fr 1fr 1fr 1fr; }
.sorted { grid-template-columns: 1.1fr 1fr 1fr; background: linear-gradient(var(--select) 0 0) var(--bg); }
.sorted > * { padding-inline: 8px; }
.sorted { outline: 2px solid var(--accent); outline-offset: -1px; }

/* A run of cells outlined as one */
.ref, .new { --edge: var(--accent); --wash: var(--select); background: var(--wash); }
.ref { --edge: var(--blue); --wash: light-dark(#0a62d00f, #6caeff1a); }
.ref::after, .new::after { content: ''; position: absolute; inset: 0 -1px -1px; border: solid var(--edge); border-width: 0 1.5px; }
.ref.first::after, .new.first::after { top: -1px; border-top-width: 1.5px; }
.ref.last::after, .new.last::after { border-bottom-width: 1.5px; }

.editing { text-align: left; z-index: 1; }
.editing::before { content: ''; position: absolute; inset: -1px; border: 2px solid var(--accent); }
.editing i { color: var(--blue); font-style: normal; }
.hint { position: absolute; right: 0; bottom: -2px; padding: 6px 11px; border-radius: 8px; background: var(--panel); box-shadow: var(--float); color: var(--muted); font-size: 13px; line-height: 18px; }
.hint b { color: var(--text); font-weight: 600; }
.formula { margin-bottom: 42px; }

.swatches { display: flex; justify-content: space-between; margin-bottom: 20px; }
.swatches span { width: 24px; height: 24px; border-radius: 50%; background: var(--fill); box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--ink) 25%, transparent); }
.swatches .on { box-shadow: 0 0 0 2px var(--bg), 0 0 0 4px var(--accent); }
.sheet .green { background: var(--fill); }
.sheet .ink { color: var(--ink); }
.gray { --fill: light-dark(#f1f1f4, #303034); --ink: light-dark(#75757a, #9a9aa0); }
.red { --fill: light-dark(#ffe3e0, #532a28); --ink: light-dark(#d0021b, #ff7b74); }
.orange { --fill: light-dark(#ffead5, #523620); --ink: light-dark(#c04c00, #ffa24d); }
.yellow { --fill: light-dark(#fff4c7, #4b4119); --ink: light-dark(#8f6b00, #f7ce46); }
.green { --fill: light-dark(#dcf5e1, #1f4429); --ink: light-dark(#1b8040, #4cd673); }
.teal { --fill: light-dark(#d8f2f2, #1c4345); --ink: light-dark(#0b7a84, #5cd5de); }
.blue { --fill: light-dark(#dfecff, #22395c); --ink: light-dark(#0a62d0, #6caeff); }
.purple { --fill: light-dark(#ece5fd, #3d3159); --ink: light-dark(#7d3fc2, #c79bff); }
.pink { --fill: light-dark(#ffe4ef, #512b3d); --ink: light-dark(#c4276b, #ff86b5); }
.new.red { color: var(--ink); }

/* Menus, as macOS draws them */
.menu { display: grid; padding: 5px; border-radius: 10px; background: var(--panel); box-shadow: var(--float); font-size: 13px; line-height: 18px; }
.menu span { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 3px 9px; border-radius: 6px; white-space: nowrap; }
.menu .on { background: var(--accent); color: var(--on-accent); }
.menu em { width: 5px; height: 5px; border: solid currentColor; border-width: 1.5px 1.5px 0 0; opacity: 0.7; transform: rotate(45deg); }
.menu hr { width: auto; margin: 5px 9px; border: 0; border-top: 1px solid light-dark(#0000001a, #ffffff24); }
.menus { position: relative; display: flex; align-items: flex-start; margin: 10px 0 0 22px; }
.menus .sub { position: relative; margin: 24px 0 0 -4px; }
.places { justify-self: end; width: 100%; max-width: 230px; margin-left: auto; }
.places span { justify-content: flex-start; padding-left: 26px; position: relative; }
.places .checked::before { content: ''; position: absolute; left: 10px; top: 6px; width: 5px; height: 9px; border: solid currentColor; border-width: 0 1.6px 1.6px 0; transform: rotate(42deg); }

.ask { align-self: flex-end; max-width: 100%; margin-bottom: 16px; padding: 9px 15px; border-radius: 18px 18px 5px 18px; background: light-dark(#eeeef1, #2c2c2f); font-size: 14px; }
.csv { overflow: hidden; color: var(--muted); font: 12px/21px ui-monospace, 'SF Mono', Menlo, monospace; }

@media (max-width: 1000px) {
  .feature, .feature.wide, .feature.half { grid-column: span 6; flex-direction: column; align-items: stretch; gap: 24px; }
  .places { margin-left: 0; }
}
@media (max-width: 480px) {
  .feature { padding: 24px 20px; }
  .columns { grid-template-columns: 1.2fr 1fr 1fr; }
  .columns > :nth-child(4n + 2) { display: none; }
  .ask { font-size: 14px; }
  .menus { margin-left: 0; }
}
</style>
