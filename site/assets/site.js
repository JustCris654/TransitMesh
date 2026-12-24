// The menu is open where there is room for it and closed on a phone.
const menu = document.querySelector('.menu details')
const isSmall = matchMedia('(max-width: 56rem)')
const setMenu = () => (menu.open = !isSmall.matches)
setMenu()
isSmall.addEventListener('change', setMenu)

// A button to copy every command.
for (const block of document.querySelectorAll('.code:is([data-lang="bash"], [data-lang="yaml"], [data-lang="nginx"])')) {
  const button = document.createElement('button')
  button.type = 'button'
  button.className = 'copy'
  button.textContent = 'Copy'
  button.onclick = async () => {
    await navigator.clipboard.writeText(block.querySelector('code').textContent)
    button.textContent = 'Copied'
    setTimeout(() => (button.textContent = 'Copy'), 1500)
  }
  block.append(button)
}
