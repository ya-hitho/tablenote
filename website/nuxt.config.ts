import { wgslVitePlugin } from '@vgpu/wgsl/loader-vite'

export default defineNuxtConfig({
  compatibilityDate: '2026-12-01',
  telemetry: false,
  css: ['~/main.css'],
  features: { inlineStyles: true },
  routeRules: { '/': { prerender: true } },
  vite: { plugins: [wgslVitePlugin({ minify: true })] },
  typescript: { tsConfig: { compilerOptions: { types: ['@webgpu/types', '@vgpu/wgsl/wgsl-types'] } } },
  app: {
    head: {
      htmlAttrs: { lang: 'en' },
      link: [
        { rel: 'icon', type: 'image/png', href: '/favicon.png' },
        { rel: 'apple-touch-icon', href: '/icon.png' },
      ],
      meta: [
        { name: 'color-scheme', content: 'light dark' },
      ],
    },
  },
})
