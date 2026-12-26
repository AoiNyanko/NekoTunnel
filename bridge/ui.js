const form=document.querySelector('form')
const submit=form.querySelector('button')
const copy=document.querySelector('#copy')
function show(text,error=false){
  const out=document.querySelector('#status')
  out.textContent=text
  out.className=error?'error':''
}
function failure(e){
  show(e.message.split('Error: ').pop().slice(0,115),true)
}
window.neko.onStatus(show)
window.neko.info().then(info=>{
  if(info.error)return show(info.error,true)
  document.querySelector('#device').textContent='本机 ID  '+info.id
  document.querySelector('#go').disabled=!info.hasGo
  submit.disabled=false
  copy.disabled=false
  copy.onclick=async()=>{await navigator.clipboard.writeText(info.public);show('已复制控制端公钥，请在远端授予服务权限。')}
}).catch(failure)
form.onsubmit=async e=>{
  e.preventDefault()
  submit.disabled=true
  const data=Object.fromEntries(new FormData(form))
  form.elements.password.value=''
  form.elements.otp.value=''
  try{await window.neko.connect(data)}catch(err){failure(err)}finally{submit.disabled=false}
}
