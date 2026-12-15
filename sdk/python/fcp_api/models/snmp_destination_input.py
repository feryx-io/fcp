from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.snmp_notify import SnmpNotify
from ..models.snmp_version import SnmpVersion
from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.snmp_filter import SnmpFilter
  from ..models.snmp_user_input import SnmpUserInput





T = TypeVar("T", bound="SnmpDestinationInput")



@_attrs_define
class SnmpDestinationInput:
    """ A destination to keep. Secrets absent or null keep the ones there are.

        Attributes:
            name (str):
            host (str):
            port (int | None | Unset):
            version (SnmpVersion | Unset): The SNMP version a destination is spoken to in.
            community (None | str | Unset):
            user (None | SnmpUserInput | Unset):
            notify (SnmpNotify | Unset): Whether a destination is sent traps or informs.
            timeout_ms (int | None | Unset):
            retries (int | None | Unset):
            filter_ (SnmpFilter | Unset): What a destination is sent (`docs/SNMP.md` §2.6). Empty, the default:
                every alarm and every typed notification, and the generic notification
                for every event outside the quiet families (call, media, registration,
                presence, line, sip, ivr, flow).
            rate_per_sec (int | None | Unset):
            burst (int | None | Unset):
            enabled (bool | None | Unset):
     """

    name: str
    host: str
    port: int | None | Unset = UNSET
    version: SnmpVersion | Unset = UNSET
    community: None | str | Unset = UNSET
    user: None | SnmpUserInput | Unset = UNSET
    notify: SnmpNotify | Unset = UNSET
    timeout_ms: int | None | Unset = UNSET
    retries: int | None | Unset = UNSET
    filter_: SnmpFilter | Unset = UNSET
    rate_per_sec: int | None | Unset = UNSET
    burst: int | None | Unset = UNSET
    enabled: bool | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.snmp_filter import SnmpFilter # noqa: PLC0415
        from ..models.snmp_user_input import SnmpUserInput # noqa: PLC0415
        name = self.name

        host = self.host

        port: int | None | Unset
        if isinstance(self.port, Unset):
            port = UNSET
        else:
            port = self.port

        version: str | Unset = UNSET
        if not isinstance(self.version, Unset):
            version = self.version.value


        community: None | str | Unset
        if isinstance(self.community, Unset):
            community = UNSET
        else:
            community = self.community

        user: dict[str, Any] | None | Unset
        if isinstance(self.user, Unset):
            user = UNSET
        elif isinstance(self.user, SnmpUserInput):
            user = self.user.to_dict()
        else:
            user = self.user

        notify: str | Unset = UNSET
        if not isinstance(self.notify, Unset):
            notify = self.notify.value


        timeout_ms: int | None | Unset
        if isinstance(self.timeout_ms, Unset):
            timeout_ms = UNSET
        else:
            timeout_ms = self.timeout_ms

        retries: int | None | Unset
        if isinstance(self.retries, Unset):
            retries = UNSET
        else:
            retries = self.retries

        filter_: dict[str, Any] | Unset = UNSET
        if not isinstance(self.filter_, Unset):
            filter_ = self.filter_.to_dict()

        rate_per_sec: int | None | Unset
        if isinstance(self.rate_per_sec, Unset):
            rate_per_sec = UNSET
        else:
            rate_per_sec = self.rate_per_sec

        burst: int | None | Unset
        if isinstance(self.burst, Unset):
            burst = UNSET
        else:
            burst = self.burst

        enabled: bool | None | Unset
        if isinstance(self.enabled, Unset):
            enabled = UNSET
        else:
            enabled = self.enabled


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "name": name,
            "host": host,
        })
        if port is not UNSET:
            field_dict["port"] = port
        if version is not UNSET:
            field_dict["version"] = version
        if community is not UNSET:
            field_dict["community"] = community
        if user is not UNSET:
            field_dict["user"] = user
        if notify is not UNSET:
            field_dict["notify"] = notify
        if timeout_ms is not UNSET:
            field_dict["timeout_ms"] = timeout_ms
        if retries is not UNSET:
            field_dict["retries"] = retries
        if filter_ is not UNSET:
            field_dict["filter"] = filter_
        if rate_per_sec is not UNSET:
            field_dict["rate_per_sec"] = rate_per_sec
        if burst is not UNSET:
            field_dict["burst"] = burst
        if enabled is not UNSET:
            field_dict["enabled"] = enabled

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.snmp_filter import SnmpFilter # noqa: PLC0415
        from ..models.snmp_user_input import SnmpUserInput # noqa: PLC0415
        d = dict(src_dict)
        name = d.pop("name")

        host = d.pop("host")

        def _parse_port(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        port = _parse_port(d.pop("port", UNSET))


        _version = d.pop("version", UNSET)
        version: SnmpVersion | Unset
        if isinstance(_version,  Unset):
            version = UNSET
        else:
            version = SnmpVersion(_version)




        def _parse_community(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        community = _parse_community(d.pop("community", UNSET))


        def _parse_user(data: object) -> None | SnmpUserInput | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                user_type_0 = SnmpUserInput.from_dict(data)



                return user_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | SnmpUserInput | Unset, data)

        user = _parse_user(d.pop("user", UNSET))


        _notify = d.pop("notify", UNSET)
        notify: SnmpNotify | Unset
        if isinstance(_notify,  Unset):
            notify = UNSET
        else:
            notify = SnmpNotify(_notify)




        def _parse_timeout_ms(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        timeout_ms = _parse_timeout_ms(d.pop("timeout_ms", UNSET))


        def _parse_retries(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        retries = _parse_retries(d.pop("retries", UNSET))


        _filter_ = d.pop("filter", UNSET)
        filter_: SnmpFilter | Unset
        if isinstance(_filter_,  Unset):
            filter_ = UNSET
        else:
            filter_ = SnmpFilter.from_dict(_filter_)




        def _parse_rate_per_sec(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        rate_per_sec = _parse_rate_per_sec(d.pop("rate_per_sec", UNSET))


        def _parse_burst(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        burst = _parse_burst(d.pop("burst", UNSET))


        def _parse_enabled(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        enabled = _parse_enabled(d.pop("enabled", UNSET))


        snmp_destination_input = cls(
            name=name,
            host=host,
            port=port,
            version=version,
            community=community,
            user=user,
            notify=notify,
            timeout_ms=timeout_ms,
            retries=retries,
            filter_=filter_,
            rate_per_sec=rate_per_sec,
            burst=burst,
            enabled=enabled,
        )


        snmp_destination_input.additional_properties = d
        return snmp_destination_input

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
