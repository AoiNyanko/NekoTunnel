// Only record known fields. The runtime can include addresses in error chains.
function errorClass(line){
  if(line.includes('direct QUIC offer not received'))return 'quic_offer_missing'
  if(/peer closed/i.test(line))return 'peer_closed'
  if(/connection refused|actively refused|os error (111|10061)\b/i.test(line))return 'connection_refused'
  if(/Failed to connect to .*deadline has elapsed/.test(line))return 'tcp_connect_deadline'
  if(/timeout|timed out|deadline/i.test(line))return 'timeout'
  if(/login refused/i.test(line))return 'login_refused'
}

export function routeReport(route){
  if(!['tcp','auto','relay','direct'].includes(route))throw Error('invalid route')
  const row={route}
  let cause
  function status(line,ms){
    const signalling=/^route trace: dial: .* signalling=(v[46])\b/.exec(line)
    if(signalling){row.signalling=signalling[1];row.signal_ms=ms}
    const listener=/^route trace: tcp: reverse-listening=(true|false)$/.exec(line)
    if(listener)row.reverse_listener=listener[1]==='true'
    if(line.startsWith('route trace: reply:'))row.reply_ms=ms
    const tcp=/^route trace: tcp: selected=(inbound|outbound)$/.exec(line)
    if(tcp){row.tcp=tcp[1];row.transport_ms=ms}
    const quic=/^route trace: v([46]) QUIC connected=(true|false) elapsed=(\d+)ms$/.exec(line)
    if(quic){
      row['quic'+quic[1]+'_ms']=Number(quic[3])
      row['quic'+quic[1]+'_connected']=quic[2]==='true'
      if(quic[2]==='true')row.transport_ms=ms
    }
    if(line.includes('direct QUIC offer not received'))row.offer_missed=true
    const login=/^authenticated path=(lan|tcp-punch|quic6?|hbbr)\b/.exec(line)
    if(login){row.path=login[1];row.login_ms=ms;cause=undefined}
    if(!line.startsWith('route trace:')&&!line.startsWith('direct failed:'))cause??=errorClass(line)
  }
  function failure(stage,error){
    if(stage==='connect'&&row.transport_ms!=null)stage='login'
    return {...row,ok:false,stage,error:cause??errorClass(error.message)??'other'}
  }
  return {row,status,failure}
}
