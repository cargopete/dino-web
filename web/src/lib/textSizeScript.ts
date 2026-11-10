export const TEXT_SIZE_KEY = "dancho.textSize";

// Runs in <head> before first paint, so a stored size does not flash in at normal first.
export const TEXT_SIZE_SCRIPT = `try{var s=localStorage.getItem(${JSON.stringify(TEXT_SIZE_KEY)});if(s==="small"||s==="large")document.documentElement.dataset.textSize=s}catch(e){}`;
