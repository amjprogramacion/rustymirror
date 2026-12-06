import { createApp } from 'vue'
import { createPinia } from 'pinia'
import App from './App.vue'
import { useDuplicatesStore } from './store/duplicates'
import { useDuplicatesHistoryStore } from './store/duplicatesHistory'
import { useMetadataHistoryStore } from './store/metadataHistory'
import { useOrganizerHistoryStore } from './store/organizerHistory'

import './styles/tokens.css'
import './styles/base.css'

const app = createApp(App)
const pinia = createPinia()
app.use(pinia)

// Load persisted scan histories and duplicate reviews before mounting
const history = useDuplicatesHistoryStore()
const metadataHistory = useMetadataHistoryStore()
const organizerHistory = useOrganizerHistoryStore()
const duplicates = useDuplicatesStore()
Promise.all([history.load(), metadataHistory.load(), organizerHistory.load(), duplicates.loadReviews()]).then(() => {
  history.checkFolderStatus()
  metadataHistory.checkFolderStatus()
  organizerHistory.checkFolderStatus()
}).finally(() => app.mount('#app'))
