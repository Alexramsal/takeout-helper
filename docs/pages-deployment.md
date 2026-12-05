# GitHub Pages deployment

The English landing page is `docs/index.html`; Spanish is `docs/es/index.html`. The presentation demo uses fixed sample data and never requests or uploads files. Download buttons deliberately point to the named beta assets. Update the version label and asset URLs in both landing pages when publishing another version.

1. In `Alexramsal/takeout-helper`, open **Settings → Pages → Build and deployment**.
2. Select **Deploy from a branch**, `main`, and `/docs`, then save. Do this after merging the site.
3. Check both URLs and submit `https://alexramsal.github.io/takeout-helper/sitemap.xml` in a verified Google Search Console property for the project URL. Use URL Inspection to check the English and Spanish landing pages.

## robots.txt and host scope

GitHub Pages project sites publish under `/takeout-helper/` on the account host. Crawlers only read the host-level `https://alexramsal.github.io/robots.txt`, not the project copy at `/takeout-helper/robots.txt`. The project copy is a template. By default crawling is allowed when the host returns 404 for robots.txt; no separate host site is necessary to submit the sitemap or be indexed.

If using an account site (`Alexramsal/alexramsal.github.io`), place the robots file in its published root. Preserve any existing rules for other projects when adding the sitemap or changing crawler rules. The explicit OAI-SearchBot group allows ChatGPT search crawling; it does not set a separate training policy. With a dedicated custom domain, use the same file at its root and update the sitemap, canonical URLs, language alternates and social metadata to the final host. Do not configure a custom domain without confirming control of it.

Sources: [GitHub Pages site types](https://docs.github.com/en/pages/getting-started-with-github-pages/what-is-github-pages), [Google robots.txt rules](https://developers.google.com/crawling/docs/robots-txt/create-robots-txt), [Google sitemaps](https://developers.google.com/search/docs/crawling-indexing/sitemaps/build-sitemap), [OpenAI crawlers](https://developers.openai.com/api/docs/bots). No ranking, indexing or AI citation is guaranteed.
