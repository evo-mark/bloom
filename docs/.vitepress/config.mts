import { defineConfig } from 'vitepress'

// GitHub Pages serves the site from https://evo-mark.github.io/bloom/, so
// docs:deploy builds with DOCS_BASE=/bloom/. Everything else uses the root.
const base = process.env.DOCS_BASE ?? '/'

// https://vitepress.dev/reference/site-config
export default defineConfig({
  title: "Bloom",
  description: "A disc, music and video player for Linux",
  lang: 'en-GB',
  base,
  head: [['link', { rel: 'icon', type: 'image/svg+xml', href: `${base}logo.svg` }]],
  themeConfig: {
    // https://vitepress.dev/reference/default-theme-config
    logo: '/logo.svg',

    nav: [
      { text: 'Guide', link: '/guide/getting-started' },
      { text: 'Download', link: 'https://github.com/evo-mark/bloom/releases/latest' }
    ],

    sidebar: [
      {
        text: 'Getting started',
        items: [
          { text: 'Installing Bloom', link: '/guide/getting-started' },
          { text: 'Adding your keys', link: '/guide/keys' }
        ]
      },
      {
        text: 'Using Bloom',
        items: [
          { text: 'Playing a disc', link: '/guide/playing' },
          { text: 'Audio and subtitles', link: '/guide/audio-and-subtitles' },
          { text: 'Films and TV', link: '/guide/videos' },
          { text: 'Music', link: '/guide/music' },
          { text: 'Audio CDs', link: '/guide/audio-cds' },
          { text: 'Home, recent and playlists', link: '/guide/playlists' },
          { text: 'Screenshots and the mini-player', link: '/guide/extras' },
          { text: 'Keyboard shortcuts', link: '/guide/shortcuts' }
        ]
      },
      {
        text: 'Reference',
        items: [
          { text: 'Settings', link: '/guide/settings' },
          { text: 'Troubleshooting', link: '/guide/troubleshooting' }
        ]
      }
    ],

    socialLinks: [
      { icon: 'github', link: 'https://github.com/evo-mark/bloom' }
    ],

    search: { provider: 'local' }
  }
})
