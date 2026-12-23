<script setup lang="ts">
// A slow green gradient drawn with WebGPU. Without WebGPU, a simpler CSS one drifts in its place.
const canvas = useTemplateRef('canvas')
const drawn = ref(false)
let stop = () => {}
let gone = false

onMounted(async () => {
  if (!navigator.gpu) return
  try {
    const [vgpu, { default: shader }] = await Promise.all([import('vgpu'), import('./aurora.wgsl')])
    const gpu = await vgpu.init({ powerPreference: 'low-power' })
    if (gone || !canvas.value) return gpu.dispose()

    const surface = vgpu.surface(gpu, canvas.value, { dpr: 1, alphaMode: 'premultiplied', clearColor: [0, 0, 0, 0] })
    const dark = matchMedia('(prefers-color-scheme: dark)')
    const still = matchMedia('(prefers-reduced-motion: reduce)')
    const aurora = vgpu.effect(gpu, shader, { set: { params: { time: 0, aspect: 1, dark: 0 } } })
    let time = 20
    let last = 0
    const paint = (frame: import('vgpu').Frame) => {
      const now = performance.now()
      if (!still.matches) time += Math.min(now - last, 50) / 1000
      last = now
      const [width, height] = surface.size
      aurora.set({ params: { time, aspect: width / height, dark: dark.matches ? 1 : 0 } })
      frame.pass(surface, aurora)
      drawn.value = true
    }

    // Moves only while it can be seen, and not at all for people who ask for less motion.
    let loop: { stop(): void } | undefined
    let seen = true
    const update = () => {
      loop?.stop()
      loop = undefined
      if (seen && !still.matches) loop = vgpu.frameLoop(gpu, paint, { fps: 60 })
      else if (seen) vgpu.frame(gpu, paint)
    }
    const watch = new IntersectionObserver(([entry]) => {
      seen = entry!.isIntersecting
      update()
    })
    watch.observe(canvas.value)
    dark.addEventListener('change', update)
    still.addEventListener('change', update)
    surface.onResize(() => { if (still.matches) update() })

    stop = () => {
      watch.disconnect()
      dark.removeEventListener('change', update)
      still.removeEventListener('change', update)
      gpu.dispose()
    }
  }
  catch (error) {
    console.warn('The moving gradient is off:', error)
  }
})
onBeforeUnmount(() => {
  gone = true
  stop()
})
</script>

<template>
  <div class="aurora" :class="{ drawn }" aria-hidden="true">
    <canvas ref="canvas" />
  </div>
</template>

<style>
.aurora { position: absolute; inset: 0 0 auto; z-index: -1; height: 480px; overflow: hidden; pointer-events: none; mask-image: linear-gradient(#000 45%, transparent); }
.aurora::before, .aurora::after { content: ''; position: absolute; inset: -30% -20% 0; animation: drift 9s ease-in-out infinite alternate; }
.aurora::before {
  background:
    radial-gradient(45% 75% at 25% 20%, light-dark(#8feda366, #1a9e474d), transparent),
    radial-gradient(35% 55% at 60% 15%, light-dark(#dbfaccb3, #3fbf5520), transparent);
}
.aurora::after { background: radial-gradient(45% 80% at 78% 20%, light-dark(#6bdba366, #0a7a524d), transparent); animation-duration: 12s; animation-direction: alternate-reverse; }
@keyframes drift {
  from { transform: translate(-9%, -8%) scale(0.95); }
  to { transform: translate(9%, 8%) scale(1.15); }
}
@media (prefers-reduced-motion: reduce) { .aurora::before, .aurora::after { animation: none; } }
.aurora canvas { position: absolute; inset: 0; z-index: 1; width: 100%; height: 100%; opacity: 0; transition: opacity 400ms; }
.aurora.drawn canvas { opacity: 1; }
.aurora.drawn::before, .aurora.drawn::after { display: none; }
</style>
