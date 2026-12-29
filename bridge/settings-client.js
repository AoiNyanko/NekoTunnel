// Browser half of @aoinyanko/dsh-nekotunnel. Uses Harness's shared React.
window.__ModuleLoader__.load({
  id:'@aoinyanko/dsh-nekotunnel',
  factory(require){
    const {createElement:h,useState,useEffect,useRef}=require('react')
    const endpoint='/api/nekotunnel/settings'
    async function call(action,params={}){
      const response=await fetch(endpoint,{method:'POST',credentials:'same-origin',redirect:'error',
        headers:{'Content-Type':'application/json','X-NekoTunnel':'1'},body:JSON.stringify({action,...params})})
      if(!response.ok)throw Error(String(response.status))
      return response.json()
    }
    function row(...children){return h('div',{className:'nt-row'},...children)}
    function hint(text){return h('p',{className:'nt-hint'},text)}
    function button(text,onClick,disabled=false,main=false){
      return h('button',{type:'button',className:main?'nt-main':'',onClick,disabled},text)
    }
    function field(title,value,set,opts={}){
      return h('label',null,title,h('input',{value,onChange:e=>set(e.target.value),autoComplete:'off',spellCheck:false,...opts}))
    }
    function Server({profile,busy,run}){
      const [host,H]=useState(profile?.server||'')
      const [relay,R]=useState(profile?.relay||'')
      const [key,K]=useState(profile?.key||'')
      const [api,A]=useState(profile?.api||'')
      const [encoded,E]=useState(''),[paste,P]=useState(false)
      const server=paste?encoded.trim():JSON.stringify({host,relay,key,api})
      return h('div',{className:'nt-pane'},
        hint('主控与被控共用服务器配置，各自保留独立的设备 ID。请只使用可信服务器。'),
        paste?h('label',null,'RustDesk 导出配置',h('textarea',{value:encoded,rows:3,spellCheck:false,
          onChange:e=>E(e.target.value),placeholder:'粘贴服务器配置或 config=…'})):
          h('div',{className:'nt-grid'},
            field('ID 服务器',host,H,{placeholder:'example.com:21116'}),
            field('中继服务器（可选）',relay,R,{placeholder:'留空时自动推断'}),
            field('服务器公钥 Key',key,K,{placeholder:'服务器公钥，不是设备私钥'}),
            field('API 地址（可选）',api,A,{placeholder:'https://example.com'})),
        row(button('保存配置',()=>run('save',{server}),busy||(paste?!server:!host.trim()||!key.trim()),true),
          button(paste?'手动填写':'导入 RustDesk 配置',()=>P(!paste),busy)),
        profile&&hint('切换服务器前请先断开连接并停止共享。保存后需重新启用随宿主启动。'))
    }
    function approvals(items,run,busy,remote=false){
      return (items||[]).map(x=>h('div',{className:'nt-entry',key:x.id},
        h('strong',null,'接入申请 · '+(x.client_id||'未知 ID')),
        h('code',null,x.key),hint((x.services||[]).join(' · ')),
        row(!remote&&x.client_id&&button('同意并记住',()=>run('approve_remember',{id:x.id}),busy),
          ...['approve','deny'].map(cmd=>button(cmd==='approve'?'同意此次接入':'拒绝',
          ()=>run(remote?'remote':cmd,{cmd,id:x.id}),busy)))))
    }
    function Policy({profile,busy,run}){
      const [mode,M]=useState(profile.mode),[enabled,A]=useState(profile.enabled),[ids,I]=useState(profile.ids.join(', '))
      const list=Array.from(new Set(ids.split(/[\s,，]+/).filter(Boolean)))
      const changed=mode!==profile.mode||enabled!==profile.enabled||list.slice().sort().join(',')!==profile.ids.join(',')
      return h('details',null,
        h('summary',null,'接入方式与 ID 白名单'),
        h('div',{className:'nt-pane'},
          h('label',null,'接入方式',h('select',{value:mode,onChange:e=>M(e.target.value)},
            h('option',{value:'both'},'密码或机主批准'),h('option',{value:'password'},'仅密码'),
            h('option',{value:'approve'},'仅机主批准'))),
          h('label',{className:'nt-check'},h('input',{type:'checkbox',checked:enabled,onChange:e=>A(e.target.checked)}),'仅允许以下主控 ID'),
          field('允许的主控 ID',ids,I,{placeholder:'用逗号或空格分隔'}),
          hint('白名单是额外限制。请填写主控 ID，连接时仍需通过验证。'),
          row(button('保存接入设置',()=>run('policy',{mode,enabled,ids:list}),busy||!changed||(enabled&&!list.length)))))
    }
    function PermanentPassword({busy,run,sharing,mode}){
      const [password,P]=useState(''),[repeat,R]=useState(''),[message,M]=useState('')
      const valid=/^[^\x00-\x1f\x7f-\x9f]{12,128}$/u.test(password)&&password.trim()===password
      const reset=()=>{P('');R('');M('')}
      async function change(clear){
        const warning=sharing?'这会断开当前接入本机的设备。':''
        if((clear||sharing)&&!window.confirm((clear?'清除固定密码？':'更改固定密码？')+warning))return
        const result=clear?run('clear_password'):run('set_password',{password})
        reset()
        if(await result)M(clear?'已清除固定密码。':'固定密码已保存，重启后仍然有效。')
      }
      return h('details',{onToggle:e=>{if(!e.currentTarget.open)reset()}},
        h('summary',null,'固定密码'),
        h('div',{className:'nt-pane'},
          hint(mode==='approve'?'当前为仅机主批准。切换到允许密码的接入方式后，固定密码才可使用。':
            '固定密码与临时密码都可以登录。固定密码不会随临时密码轮换。'),
          h('div',{className:'nt-grid'},
            field('新固定密码',password,v=>{P(v);M('')},{type:'password',autoComplete:'new-password',placeholder:'12 至 128 个字符'}),
            field('再次输入',repeat,R,{type:'password',autoComplete:'new-password'})),
          password&&!valid&&hint('请输入 12 至 128 个字符，首尾不要留空格。'),
          repeat&&repeat!==password&&hint('两次输入不一致。'),
          row(button('保存固定密码',()=>change(false),busy||!valid||password!==repeat,true),
            button('清除固定密码',()=>change(true),busy)),
          message&&h('p',{role:'status'},message)))
    }
    function Share({data:d,busy,run}){
      const [show,S]=useState(false)
      return h('div',{className:'nt-pane'},
        row(h('strong',null,'本机共享 ID'),h('code',null,d.profile.id)),
        hint('允许接入的设备能完整操作此 Harness，包括修改设置、读写文件和执行命令。'),
        d.external?hint('独立运行时正在管理共享，请在启动它的终端中操作。'):
        row(button(d.sharing?'停止共享':'开启共享',()=>run(d.sharing?'stop':'start'),busy,!d.sharing),
          h('label',{className:'nt-check'},h('input',{type:'checkbox',checked:d.auto,disabled:busy,
            onChange:e=>run('auto',{enabled:e.target.checked})}),'随 Harness 启动共享')),
        !d.sharing&&!d.external&&h(Policy,{profile:d.profile,busy,run}),
        d.sharing&&d.password&&row('临时密码',h('code',null,show?d.password:'••••••••'),
          button(show?'隐藏':'显示',()=>S(!show)),button('换一换',()=>run('refresh_password'),busy)),
        !d.external&&h(PermanentPassword,{busy,run,sharing:d.sharing,mode:d.profile.mode}),
        ...approvals(d.pending,run,busy),
        ...(d.sessions||[]).map(x=>h('div',{key:x.session,className:'nt-entry'},
          h('strong',null,'在线设备 · '+(x.client_id||'未知 ID')),h('code',null,x.key),
          row(button(x.delegated?'撤销代审':'委托审批',()=>run(x.delegated?'revoke':'delegate',{session:x.session}),busy),
            button('断开设备',()=>run('disconnect',{session:x.session}),busy)))),
        !!d.devices?.length&&h('div',null,
          h('strong',null,'接入记录'),
          hint('记住后，具有相同 ID 和公钥的设备再次申请相同权限时自动通过。代审仅当次有效。'),
          ...[...d.devices].sort((a,b)=>b.last_login-a.last_login).map(x=>{
            const online=d.sessions?.some(s=>s.key===x.key&&s.client_id===x.client_id)
            return h('div',{key:x.id,className:'nt-entry'},
              row(h('strong',null,x.client_id),h('span',null,online?'在线':'离线'),h('span',null,x.trusted?'已记住许可':'需要验证')),
              hint('最近接入 · '+new Date(x.last_login).toLocaleString()),
              h('details',null,h('summary',null,'设备公钥'),h('code',null,x.key)),
              button(x.trusted?'撤销许可并移除':'移除记录',()=>{
                if(confirm('移除记录将断开该设备的所有连接，并撤销已记住的许可。仍可使用有效密码或重新申请接入。'))run('forget',{device:x.id})
              },busy||d.external))
          })))
    }
    function Connect({data:d,busy,run}){
      const [id,I]=useState(''),[password,P]=useState(''),[otp,O]=useState(''),[route,R]=useState('auto')
      const [requests,Q]=useState(null)
      const [error,E]=useState('')
      async function list(){
        try{Q((await call('remote',{cmd:'list'})).pending);E('')}
        catch{E('请先由远端机主向当前连接委托审批。')}
      }
      async function open(){
        try{
          const {url,ticket}=await call('launch')
          const form=document.createElement('form')
          const input=document.createElement('input')
          Object.assign(form,{action:url,method:'post',target:'_blank',rel:'noopener'})
          Object.assign(input,{type:'hidden',name:'ticket',value:ticket})
          form.append(input)
          document.body.append(form)
          form.submit()
          form.remove()
        }catch{E('打开失败，请检查连接并允许打开新标签页。')}
      }
      if(d.remote)return h('div',{className:'nt-pane'},
        h('strong',null,'已连接 · '+d.remote.peer+' · '+d.remote.path),
        hint('在新标签页操作远端工作区。打开其中的设置即可修改远端 Harness 配置。'),
        row(button('打开远程工作区',open,false,true),button('查看接入申请',list,busy),button('断开连接',()=>run('close'),busy)),
        requests?.length===0&&hint('当前没有待处理的申请。'),
        ...approvals(requests,async(...args)=>{await run(...args);await list()},busy,true),error&&hint(error))
      if(d.connecting)return row('正在连接或等待机主批准…',button('取消连接',()=>run('close')))
      return h('div',{className:'nt-pane'},hint('本机主控 ID · '+d.profile.controller),
        h('div',{className:'nt-grid'},
          field('远端设备 ID',id,I,{placeholder:'输入 RustDesk ID'}),
          field('密码',password,P,{type:'password',autoComplete:'new-password',placeholder:'留空申请机主批准'}),
          field('二次验证码（可选）',otp,O,{inputMode:'numeric',maxLength:6}),
          h('label',null,'连接方式',h('select',{value:route,onChange:e=>R(e.target.value)},
            ...Object.entries({auto:'自动选择',direct:'直连',tcp:'TCP 直连',relay:'强制中继'}).map(([value,label])=>h('option',{key:value,value},label))))),
        row(button('连接设备',()=>{run('connect',{peer:id.trim(),password,otp,route});P('');O('')},
          busy||!id.trim(),true)))
    }
    // The shell remains mounted when the settings dialog is closed. Do not
    // fetch Host credentials here or request OS notification permissions.
    function ApprovalNotice(){
      const [items,set]=useState([]),[working,W]=useState(false),[failure,F]=useState(null)
      const seq=useRef(0)
      async function refresh(){
        const n=++seq.current
        if(document.hidden){set([]);return}
        try{
          const {pending}=await call('notices')
          if(n===seq.current)set(pending)
        }catch{if(n===seq.current)set([])}
      }
      useEffect(()=>{
        if(!['localhost','127.0.0.1'].includes(location.hostname))return
        let timer
        const poll=async()=>{
          clearTimeout(timer)
          if(document.hidden){seq.current++;set([]);return}
          timer=setTimeout(poll,2000)
          await refresh()
        }
        poll()
        document.addEventListener('visibilitychange',poll)
        return ()=>{seq.current++;clearTimeout(timer);document.removeEventListener('visibilitychange',poll)}
      },[])
      const item=items[0]
      if(!item)return null
      async function decide(action){
        W(true);F(null)
        try{await call(action,{id:item.id})}
        catch{F(item.id)}
        finally{await refresh();W(false)}
      }
      return h('aside',{key:item.id,className:'nt-config nt-notice',role:'region','aria-label':'NekoTunnel 接入申请'},
        row(h('h3',{role:'alert'},'NekoTunnel · 接入申请'+(items.length>1?' ('+items.length+')':'')),
          h('span',null,Math.max(0,60-item.age_secs)+' 秒')),
        h('strong',null,'主控 ID · '+(item.client_id||'未知')),
        hint('同意后，该设备能操作本机 Harness、修改文件和执行命令。'),
        h('details',null,h('summary',null,'核对设备公钥'),h('code',null,item.key)),
        failure===item.id&&hint('操作未确认，请核对申请状态。'),
        row(button('拒绝',()=>decide('deny'),working),item.client_id&&button('同意并记住',()=>decide('approve_remember'),working),
          button('同意此次接入',()=>decide('approve'),working,true)))
    }
    function Panel(){
      const [data,D]=useState(null),[tab,T]=useState('connect'),[busy,B]=useState(false),[error,E]=useState('')
      const life=useRef(0),seq=useRef(0)
      async function refresh(){
        const n=++seq.current
        try{
          const d=await call('status')
          if(n===seq.current)D(d)
        }catch(e){if(n===seq.current)D(null)}
      }
      useEffect(()=>{
        life.current++
        refresh()
        const t=setInterval(()=>{if(!document.hidden)refresh()},3000)
        return ()=>{life.current++;seq.current++;clearInterval(t)}
      },[])
      async function run(action,args){
        const gen=life.current
        B(true);E('')
        try{
          await call(action,args)
          if(action==='save')T('connect')
          return true
        }catch{
          E(action==='save'?'保存失败，请检查服务器地址和公钥，并确认已停止共享。':
            action==='connect'?'连接未完成，请核对设备 ID、密码和审批结果。':
            action==='policy'?'保存失败，请检查主控 ID。启用白名单时至少需要一个有效 ID。':
            action==='start'?'共享未启动，请核对服务器、公钥和网络。':'操作未完成，请核对设备状态和权限。')
        }finally{if(gen===life.current){await refresh();B(false)}}
      }
      if(!data)return null
      const current=data.profile?tab:'server'
      const View={connect:Connect,share:Share,server:Server}[current]
      return h('section',{className:'nt-config','aria-label':'NekoTunnel'},
        row(h('h3',null,'NekoTunnel'),h('span',{className:data.sharing?'nt-live':''},data.sharing?'正在共享':data.external?'独立运行时':'共享已关闭')),
        data.profile?row(...Object.entries({connect:'连接远端',share:'共享本机',server:'服务器'}).map(([value,label])=>
          h('button',{key:value,type:'button','aria-pressed':value===current,onClick:()=>{T(value);E('')}},
            label+(value==='share'&&data.pending?.length?' ('+data.pending.length+')':'')))):hint('初次使用，请先配置 RustDesk 服务器。'),
        h(View,{data,profile:data.profile,busy,run}),error&&h('p',{role:'alert'},error))
    }
    return {inject:['slots'],apply(ctx){
      const slot=window.dshDesktop?'settings.section':'settings.remoteConnection.extensions'
      ctx.slots.inject(slot,()=>ctx.slots.register({name:slot,id:'nekotunnel',order:30,label:()=>'NekoTunnel'},Panel))
      ctx.slots.inject('shell.overlay',()=>ctx.slots.register({name:'shell.overlay',id:'nekotunnel-approval'},ApprovalNotice))
    }}
  },
  meta:()=>({stylesheets:{'settings.css':{text:()=>`
    .nt-config{border-top:1px solid var(--dsw-alias-border-l2,#8884);padding:20px 0;container-type:inline-size;color:inherit;text-align:start;font-size:14px}
    .nt-config h3{margin:0 auto 0 0;font-size:17px;font-weight:600}
    .nt-config .nt-row,.nt-config .nt-check{display:flex;align-items:center;gap:10px;flex-wrap:wrap}
    .nt-config .nt-row+.nt-row{margin-top:16px}
    .nt-config .nt-pane,.nt-config .nt-entry{display:grid;gap:14px;margin-top:14px}
    .nt-config .nt-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(235px,100%),1fr));gap:14px}
    .nt-config .nt-pane,.nt-config .nt-entry{padding:16px;background:color-mix(in srgb,currentColor 4%,transparent);border-radius:14px}
    .nt-config label{display:grid;gap:7px;font-size:13px;min-width:0}
    .nt-config :is(input:not([type=checkbox]),select,textarea,button){min-width:0;font:inherit;color:inherit;background:transparent;border:1px solid var(--dsw-alias-border-l2,#8885);border-radius:9px;padding:8px 11px}
    .nt-config :is(input:not([type=checkbox]),textarea,select){width:100%;box-sizing:border-box}
    .nt-config summary,.nt-config button{cursor:pointer}.nt-config button:disabled{opacity:.5;cursor:default}
    .nt-config button:not(:disabled):hover{background-color:color-mix(in srgb,currentColor 8%,transparent)}
    .nt-config button[aria-pressed=true],.nt-config button.nt-main:not(:disabled){color:#fff;background:#3459ba;border-color:#3459ba}
    .nt-config code{overflow-wrap:anywhere;font-size:14px}.nt-config .nt-live{color:#188457}
    .nt-config p{margin:0;line-height:1.6}.nt-config>p{margin-top:10px}.nt-config .nt-hint{opacity:.76;font-size:13px}
    .nt-config [role=alert]{color:#cc493b}
    .nt-config.nt-notice{position:fixed;left:18px;bottom:18px;z-index:1000;pointer-events:auto;box-sizing:border-box;width:min(356px,calc(100vw - 36px));max-height:calc(100dvh - 36px);overflow:auto;display:grid;gap:10px;padding:18px;background:Canvas;color:CanvasText;color-scheme:light dark;border:1px solid #8885;border-radius:16px;box-shadow:0 6px 30px #0003}
    .nt-notice h3[role=alert]{color:inherit;font-size:15px}
    .nt-notice .nt-row:last-child{justify-content:flex-end}
    .nt-notice code{display:block;margin-top:6px;font-size:12px}
  `}}})
})
