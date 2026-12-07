args <- commandArgs(trailingOnly=TRUE)
d <- read.csv(args[1])
dir <- args[2]
render <- subset(d, metric=="FPS" & grepl("^render-.*-0$",case))
render$label <- sub("-0$","",sub("^render-","",render$case))
render$label <- sub("-","   ",render$label)
labels <- unique(render$label)
png(file.path(dir,"render.png"), width=1200,height=660,res=125,type="quartz")
par(mar=c(4.5,10,3,1))
plot(NA,xlim=c(0,max(render$max)*1.12),ylim=c(0,length(labels)+1),yaxt="n",ylab="",xlab="FPS",main="Retail cgame.qvm · default indexed triangles",bty="n")
axis(2,at=seq_along(labels),labels=labels,las=1,tick=FALSE)
for(engine in c("C","Rust")){
  s <- render[render$engine==engine,]
  y <- match(s$label,labels)+ifelse(engine=="C",0.15,-0.15)
  col <- ifelse(engine=="C","#125474","#b34e23")
  segments(s$min,y,s$max,y,col=col,lwd=2)
  points(s$median,y,col=col,pch=19)
}
legend("bottomright",legend=c("C","Rust"),col=c("#125474","#b34e23"),pch=19,bty="n")
dev.off()
m <- subset(d,metric=="ns")
cdata <- subset(m,engine=="C")
rdata <- subset(m,engine=="Rust")
ratio <- rdata$median/cdata$median[match(rdata$case,cdata$case)]
png(file.path(dir,"micro.png"),width=1200,height=650,res=125,type="quartz")
par(mar=c(4.5,13,3,1))
barplot(ratio,horiz=TRUE,names.arg=sub("^micro-","",rdata$case),las=1,border=NA,col=ifelse(ratio<1,"#125474","#b34e23"),xlab="Rust median time / C median time",main="Identical inputs · time per batch")
abline(v=1,lty=2)
dev.off()
