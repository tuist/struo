import { setupCodeCopy, setupPromptCopy } from "../shared/hooks/code-copy.js";
import { setupCodeGroups } from "../shared/hooks/code-group.js";

function initializeCodeBlocks(container) {
  setupCodeCopy(container);
  setupCodeGroups(container);
  setupPromptCopy(container);
}

// Links written before a section moved still name its old heading.
function followMovedHeading(container) {
  const heading = decodeURIComponent(window.location.hash.slice(1));
  if (!heading || document.getElementById(heading)) return;
  const moved = JSON.parse(container.dataset.movedHeadings);
  if (Object.hasOwn(moved, heading)) window.location.replace(moved[heading]);
}

// Each page has its own element, so one mounting means a page was shown,
// whether by a link or by the browser's back and forward buttons.
const DocsContentHook = {
  mounted() {
    initializeCodeBlocks(this.el);
    window.dispatchEvent(new Event("docs:page-shown"));
    followMovedHeading(this.el);
  },
  updated() {
    initializeCodeBlocks(this.el);
  },
};

export default DocsContentHook;
