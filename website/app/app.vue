<script setup lang="ts">
const github = 'https://tea.brkh.work/centira/tablenote'
const download = `${github}/releases`
const description = 'A minimal, native spreadsheet app for Linux.'

useSeoMeta({
  title: 'tablenote for Linux',
  description,
  ogTitle: 'tablenote for Linux',
  ogDescription: description,
})
</script>

<template>
  <Aurora />
  <main>
    <header class="hero">
      <img class="icon" src="/icon.png" width="72" height="72" alt="">
      <h1>tablenote</h1>
      <p class="lede">A minimal, native spreadsheet app for Linux.<br> It’s like Apple Notes for Excel.</p>
      <div class="actions">
        <a class="download" :href="download">Releases</a>
        <a class="github" :href="github">
          <svg viewBox="0 0 16 16" width="16" height="16" fill="currentColor" aria-hidden="true"><path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27s1.36.09 2 .27c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z" /></svg>
          View source
        </a>
      </div>
    </header>

    <div class="shot">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="/screenshot-dark-969.webp 969w, /screenshot-dark-1938.webp 1938w" sizes="min(969px, 109vw)">
        <img src="/screenshot-light-1938.webp" srcset="/screenshot-light-969.webp 969w, /screenshot-light-1938.webp 1938w" sizes="min(969px, 109vw)" width="1938" height="1308" fetchpriority="high" alt="tablenote showing a monthly budget, with a column of spending selected and its sum, average, and count in the corner">
      </picture>
    </div>

    <Features />

    <footer>
      <p>
        <a :href="github">Source on Gitea</a>
        ·
        <a href="https://github.com/ya-hitho/tablenote/blob/main/LICENSE">MIT License</a>
      </p>
      <p class="credits">
        tablenote is a Linux port of <a href="https://github.com/taylorotwell/tables">Tables</a> by Taylor Otwell.<br>
        Built with <a href="https://github.com/anomalyco/rune">Rune</a> by Anomaly.<br>
        Worked on with <a href="https://opencode.ai">OpenCode</a> using the DeepSeek V4.1 Flash 1214 model.
      </p>
    </footer>
  </main>
</template>
