const invoke = window.__TAURI__.core.invoke
const form = document.querySelector('#setup-form')
const serverField = document.querySelector('#server-field')
const serverUrl = document.querySelector('#server-url')
const titlebarField = document.querySelector('#titlebar-field')
const autostartField = document.querySelector('#autostart-field')
const result = document.querySelector('#result')
const resultTitle = document.querySelector('#result-title')
const resultCopy = document.querySelector('#result-copy')
const resultDetails = document.querySelector('#result-details')
const spinner = document.querySelector('#spinner')
const actions = document.querySelector('#result-actions')
const installButton = document.querySelector('#install-button')
const backButton = document.querySelector('#back-button')
let remoteName = null

const selected = (name) => form.querySelector(`[name="${name}"]:checked`).value

function updateOptions() {
  const isClient = selected('role') === 'client'
  const isElectron = selected('shell') === 'electron'
  serverField.hidden = !isClient
  serverUrl.required = isClient
  autostartField.hidden = isClient
  titlebarField.hidden = !isElectron
}

form.addEventListener('change', updateOptions)
updateOptions()

form.addEventListener('submit', async (event) => {
  event.preventDefault()
  form.hidden = true
  result.hidden = false
  backButton.hidden = true
  actions.hidden = true
  spinner.hidden = false
  resultDetails.hidden = true
  resultTitle.textContent = 'Installing ShinYomi'
  resultCopy.textContent = 'Downloading and verifying the package. This may take a few minutes.'
  installButton.disabled = true

  try {
    const installed = await invoke('install', {
      role: selected('role'),
      shell: selected('shell'),
      serverUrl: serverUrl.value,
      autostart: document.querySelector('#autostart').checked,
      titlebar: document.querySelector('#titlebar').value,
    })
    remoteName = installed.remoteName
    spinner.hidden = true
    resultTitle.textContent = 'ShinYomi is ready'
    resultCopy.textContent = 'Installation completed successfully.'
    resultDetails.textContent = installed.messages
    resultDetails.hidden = !installed.messages
    actions.hidden = false
  } catch (error) {
    spinner.hidden = true
    resultTitle.textContent = 'Setup could not finish'
    resultCopy.textContent = String(error)
    backButton.hidden = false
  } finally {
    installButton.disabled = false
  }
})

backButton.addEventListener('click', () => {
  result.hidden = true
  form.hidden = false
})

document.querySelector('#open-button').addEventListener('click', async () => {
  const button = document.querySelector('#open-button')
  button.disabled = true
  try {
    await invoke('open_shinyomi', { remoteName })
    resultCopy.textContent = 'ShinYomi is opening. You can close this window.'
  } catch (error) {
    resultCopy.textContent = String(error)
  } finally {
    button.disabled = false
  }
})

document.querySelector('#close-button').addEventListener('click', () => window.close())
