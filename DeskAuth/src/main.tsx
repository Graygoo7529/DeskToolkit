import React from 'react'
import ReactDOM from 'react-dom/client'
import { initLuminousTheme } from '@desktoolkit/ui'
import '@desktoolkit/ui/styles/luminous.css'
import App from './App'
import './styles.css'

initLuminousTheme('indigo')

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
)
