// Search over search.json, which the build writes: one entry per section of the book.
const searchField = document.getElementById("search");
const resultPanel = document.getElementById("results");
const MAXIMUM_RESULTS = 12;
let sectionsPromise;

const loadSections = () => (sectionsPromise ??= fetch("search.json").then((response) => response.json()));

const escapeMarkup = (text) => text.replace(/[&<>"]/g, (character) => `&#${character.charCodeAt(0)};`);

function scoreSection(section, words) {
  const title = section.title.toLowerCase();
  const text = section.text.toLowerCase();
  let score = 0;
  for (const word of words) {
    const inTitle = title.includes(word);
    const occurrences = text.split(word).length - 1;
    if (!inTitle && occurrences === 0) return 0;
    score += (inTitle ? 40 : 0) + Math.min(occurrences, 12);
  }
  return score;
}

function excerptAround(section, word) {
  const position = Math.max(section.text.toLowerCase().indexOf(word), 0);
  const start = Math.max(position - 50, 0);
  const excerpt = section.text.slice(start, position + 90);
  return (start > 0 ? "… " : "") + escapeMarkup(excerpt) + " …";
}

async function showResults() {
  const words = searchField.value.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.join("").length < 2) {
    resultPanel.hidden = true;
    return;
  }
  const sections = await loadSections();
  const hits = sections
    .map((section) => ({ section, score: scoreSection(section, words) }))
    .filter((hit) => hit.score > 0)
    .sort((first, second) => second.score - first.score)
    .slice(0, MAXIMUM_RESULTS);
  resultPanel.innerHTML = hits.length
    ? hits.map(({ section }) => `<a href="${section.url}"><b>${escapeMarkup(section.title)}</b><span>${excerptAround(section, words[0])}</span></a>`).join("")
    : "<p>Nothing in the book matches that.</p>";
  resultPanel.hidden = false;
}

searchField.addEventListener("input", showResults);
searchField.form.addEventListener("submit", (event) => {
  event.preventDefault();
  resultPanel.querySelector("a")?.click();
});
document.addEventListener("click", (event) => {
  if (!searchField.form.contains(event.target) || event.target.closest("#results a")) resultPanel.hidden = true;
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") resultPanel.hidden = true;
});
