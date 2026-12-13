import {
  defineConfig,
  type TransformContext,
  type HeadConfig,
} from "vitepress";

type PageData = TransformContext["pageData"];

const SITE_URL = "https://evo-mark.github.io/bloom";
const SITE_NAME = "Bloom Media Player";
// The meta description for pages that don't set their own (and the home
// page's): what search results show under the title. About 150 characters.
const SITE_DESCRIPTION =
  "Bloom is a free Blu-ray, 4K UHD and DVD player for Linux with full disc menus, plus a music player, audio CD ripping and a film and TV library.";
const REPOSITORY_URL = "https://github.com/evo-mark/bloom";
const DOWNLOAD_URL = `${REPOSITORY_URL}/releases/latest`;
// The link preview for pages that don't set their own `image`: 1200 × 630.
const DEFAULT_IMAGE = "og-image.png";
const DEFAULT_IMAGE_ALT =
  "The Bloom logo, with the words: Your media at your fingertips";

// GitHub Pages serves the site from https://evo-mark.github.io/bloom/, so
// docs:deploy builds with DOCS_BASE=/bloom/. Everything else uses the root.
const base = process.env.DOCS_BASE ?? "/";

/**
 * The absolute URL of a page, from its path relative to the docs folder.
 * `guide/why.md` is `<site>/guide/why.html` and `index.md` is `<site>/`.
 */
function pageUrl(relativePath: string): string {
  const path = relativePath
    .replace(/\.md$/, ".html")
    .replace(/(^|\/)index\.html$/, "$1");

  return `${SITE_URL}/${path}`;
}

/** An image given in frontmatter, as an absolute URL. */
function imageUrl(image: string): string {
  return /^https?:\/\//.test(image)
    ? image
    : `${SITE_URL}/${image.replace(/^\//, "")}`;
}

/** JSON for a script tag, safe to put in HTML. */
function jsonLd(data: Record<string, unknown>): string {
  return JSON.stringify({ "@context": "https://schema.org", ...data }).replace(
    /</g,
    "\\u003c",
  );
}

/**
 * The SEO tags for one page, read from its frontmatter and what VitePress
 * works out from the page (its title is the first heading).
 *
 * Frontmatter a page can set:
 *
 *   title        The page title. Otherwise the first heading.
 *   description  The meta description, and the one used for sharing. Otherwise
 *                the site's.
 *   image        A picture for link previews, as a path in `public/` or a full
 *                URL. A PNG or JPEG: most sites ignore SVG. Otherwise
 *                `og-image.png`.
 *   imageAlt     What the picture shows. Otherwise the default's.
 *   canonical    The canonical URL, if it isn't the page's own.
 *   noindex      `true` to keep the page out of search results.
 *   type         Open Graph type: `article` (the default) or `website`.
 */
function seoTags(pageData: PageData): HeadConfig[] {
  const frontmatter = pageData.frontmatter ?? {};
  const isHome = frontmatter.layout === "home";

  // A page that is missing, or asks to be left out, is only marked as such.
  if (pageData.isNotFound || frontmatter.noindex === true) {
    return [["meta", { name: "robots", content: "noindex, nofollow" }]];
  }

  const title: string = pageData.title || SITE_NAME;
  const fullTitle =
    isHome || title === SITE_NAME ? title : `${title} | ${SITE_NAME}`;
  const description: string = pageData.description || SITE_DESCRIPTION;
  const url: string = frontmatter.canonical ?? pageUrl(pageData.relativePath);
  const image = imageUrl(frontmatter.image ?? DEFAULT_IMAGE);
  const imageAlt: string | undefined = frontmatter.image
    ? frontmatter.imageAlt
    : DEFAULT_IMAGE_ALT;

  const tags: HeadConfig[] = [
    ["link", { rel: "canonical", href: url }],

    ["meta", { property: "og:site_name", content: SITE_NAME }],
    ["meta", { property: "og:locale", content: "en_GB" }],
    [
      "meta",
      {
        property: "og:type",
        content: frontmatter.type ?? (isHome ? "website" : "article"),
      },
    ],
    ["meta", { property: "og:title", content: fullTitle }],
    ["meta", { property: "og:description", content: description }],
    ["meta", { property: "og:url", content: url }],

    [
      "meta",
      {
        name: "twitter:card",
        content: "summary_large_image",
      },
    ],
    ["meta", { name: "twitter:title", content: fullTitle }],
    ["meta", { name: "twitter:description", content: description }],

    ["meta", { property: "og:image", content: image }],
    ["meta", { name: "twitter:image", content: image }],
  ];

  if (imageAlt) {
    tags.push(
      ["meta", { property: "og:image:alt", content: imageAlt }],
      ["meta", { name: "twitter:image:alt", content: imageAlt }],
    );
  }

  // What the page is, for search engines and AI tools that read structured data.
  const data = isHome
    ? {
        "@type": "SoftwareApplication",
        name: SITE_NAME,
        alternateName: "Bloom",
        description,
        url,
        image,
        applicationCategory: "MultimediaApplication",
        applicationSubCategory: "Media player",
        operatingSystem: "Linux",
        downloadUrl: DOWNLOAD_URL,
        isAccessibleForFree: true,
        offers: { "@type": "Offer", price: "0", priceCurrency: "GBP" },
        license: "https://www.gnu.org/licenses/gpl-3.0.html",
        inLanguage: "en-GB",
        publisher: { "@type": "Organization", name: "Evo Mark Ltd" },
        sameAs: [REPOSITORY_URL],
      }
    : {
        "@type": "TechArticle",
        headline: title,
        description,
        url,
        image,
        inLanguage: "en-GB",
        isPartOf: { "@type": "WebSite", name: SITE_NAME, url: `${SITE_URL}/` },
        // Only when `lastUpdated` is turned on in the config.
        ...(pageData.lastUpdated
          ? { dateModified: new Date(pageData.lastUpdated).toISOString() }
          : {}),
      };

  tags.push(["script", { type: "application/ld+json" }, jsonLd(data)]);

  return tags;
}

// https://vitepress.dev/reference/site-config
export default defineConfig({
  title: "Bloom",
  // Every page's <title> is "<page> | Bloom Media Player" (the home page
  // sets its own in full); the site title, "Bloom", stays in the nav bar.
  titleTemplate: `:title | ${SITE_NAME}`,
  description: SITE_DESCRIPTION,
  lang: "en-GB",
  // "Last updated" on each page, and <lastmod> in the sitemap (from git:
  // docs:deploy builds from a full checkout).
  lastUpdated: true,
  base,
  head: [
    ["link", { rel: "icon", type: "image/svg+xml", href: `${base}logo.svg` }],
  ],
  transformHead({ pageData }) {
    return seoTags(pageData);
  },
  sitemap: {
    hostname: "https://evo-mark.github.io/bloom/",
  },
  themeConfig: {
    // https://vitepress.dev/reference/default-theme-config
    logo: "/logo.svg",

    nav: [
      { text: "Guide", link: "/guide/getting-started" },
      { text: "Download", link: DOWNLOAD_URL },
    ],

    sidebar: [
      {
        text: "Getting started",
        items: [
          { text: "Installing Bloom", link: "/guide/getting-started" },
          { text: "Adding your keys", link: "/guide/keys" },
        ],
      },
      {
        text: "Using Bloom",
        items: [
          { text: "Playing a disc", link: "/guide/playing" },
          { text: "Audio and subtitles", link: "/guide/audio-and-subtitles" },
          { text: "Films and TV", link: "/guide/videos" },
          { text: "Music", link: "/guide/music" },
          { text: "Audio CDs", link: "/guide/audio-cds" },
          { text: "Home, recent and playlists", link: "/guide/playlists" },
          { text: "Screenshots and the mini-player", link: "/guide/extras" },
          { text: "Keyboard shortcuts", link: "/guide/shortcuts" },
        ],
      },
      {
        text: "Reference",
        items: [
          { text: "Settings", link: "/guide/settings" },
          { text: "Troubleshooting", link: "/guide/troubleshooting" },
        ],
      },
    ],

    socialLinks: [
      { icon: "github", link: "https://github.com/evo-mark/bloom" },
    ],

    search: { provider: "local" },
  },
});
