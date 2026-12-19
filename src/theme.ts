const dark = matchMedia('(prefers-color-scheme: dark)');
const sync = () => document.documentElement.classList.toggle('dark', dark.matches);
dark.addEventListener('change', sync);
sync();
