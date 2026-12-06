from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.settings_change_view import SettingsChangeView
from typing import cast



def _get_kwargs(
    change: int,

) -> dict[str, Any]:
    

    

    

    _kwargs: dict[str, Any] = {
        "method": "get",
        "url": "/api/v1/system/settings/history/{change}".format(change=quote(str(change), safe=""),),
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | SettingsChangeView:
    if response.status_code == 200:
        response_200 = SettingsChangeView.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | SettingsChangeView]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    change: int,
    *,
    client: AuthenticatedClient | Client,

) -> Response[ErrorResponse | SettingsChangeView]:
    """ GET /system/settings/history/{change} — one change's keys.

    Args:
        change (int):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettingsChangeView]
     """


    kwargs = _get_kwargs(
        change=change,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    change: int,
    *,
    client: AuthenticatedClient | Client,

) -> ErrorResponse | SettingsChangeView | None:
    """ GET /system/settings/history/{change} — one change's keys.

    Args:
        change (int):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettingsChangeView
     """


    return sync_detailed(
        change=change,
client=client,

    ).parsed

async def asyncio_detailed(
    change: int,
    *,
    client: AuthenticatedClient | Client,

) -> Response[ErrorResponse | SettingsChangeView]:
    """ GET /system/settings/history/{change} — one change's keys.

    Args:
        change (int):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettingsChangeView]
     """


    kwargs = _get_kwargs(
        change=change,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    change: int,
    *,
    client: AuthenticatedClient | Client,

) -> ErrorResponse | SettingsChangeView | None:
    """ GET /system/settings/history/{change} — one change's keys.

    Args:
        change (int):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettingsChangeView
     """


    return (await asyncio_detailed(
        change=change,
client=client,

    )).parsed
