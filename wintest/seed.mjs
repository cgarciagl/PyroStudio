import { DatabaseSync } from "node:sqlite";
const db = new DatabaseSync(process.argv[2]);
db.exec(`create table ventas(id integer primary key, fecha datetime, tienda text, piezas integer, total decimal(10,2), descuento real, correo text);
with recursive s(i) as (select 1 union all select i+1 from s where i<300000)
insert into ventas select i, datetime('2020-01-01','+'||(i*200)||' seconds'), case i%3 when 0 then 'Centro' when 1 then 'Norte' else 'Sur' end, 1+i%17, round(50+(i*7919%1000)/3.0+(i%17)*20,2), i%300/10.0, 'cliente'||i||'@example.com' from s`);
db.close();
