FROM ubuntu:latest

COPY target/release/geoip /usr/local/bin

RUN chmod +x /usr/local/bin/geoip

CMD [ "geoip" ]